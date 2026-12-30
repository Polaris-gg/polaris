//! What the thread's agents do: subagents, their steps, the context and the activity.

use super::*;
use iced::widget::column;

/// Steps listed under Activity, newest first.
pub(super) const STEPS: usize = 60;

/// A tool call. The lines of a compaction and of what woke the agent are kept as one, and are none.
pub(super) fn is_step(m: &Message) -> bool {
    matches!(m, Message::Tool { .. }) && !polaris_core::compaction::is(m) && !polaris_core::background::is(m)
}

impl App {
    /// What one subagent did (the Electron app opens the agent's own thread there): what it
    /// was asked, its steps, and what it said.
    pub(super) fn subagent_view<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let Some((owner, sub)) = self.sub_shown().filter(|(owner, _)| owner.id == thread.id) else {
            return note(t, "Pick a subagent in the chat to see what it did.");
        };
        let small = |s: String, ink: Color| text(s).size(t.s(12.0)).color(ink);
        let spent = sub.ended_at.unwrap_or_else(polaris_core::model::now_secs).saturating_sub(sub.started_at);
        let mut facts = vec![polaris_core::subagent::status_label(sub.status).to_owned(), crate::popups::ago_long(spent)];
        if let Some(kind) = &sub.kind {
            facts.insert(0, kind.clone());
        }
        if let Some(tokens) = sub.tokens {
            facts.push(format!("{} tokens", tokens_short(tokens)));
        }
        let head = row![
            crate::chat::sub_mark(t, owner.provider, Some(sub.status)),
            column![text(sub.title.as_str()).size(t.s(13.0)).font(uifont::semibold()).color(t.foreground).wrapping(Wrapping::WordOrGlyph), small(facts.join(" · "), t.muted_foreground)].spacing(2).width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let mut col = Column::new().spacing(8).push(container(head).padding([4, 4]));
        let boxed = |label: &'static str, body: El<'a>| -> El<'a> {
            let inner = column![small(label.to_owned(), t.muted_foreground), body].spacing(4);
            container(inner).padding(10).width(Length::Fill).style(move |_| surface(Color { a: t.card.a * 0.5, ..t.card }, fade(t.border, 0.6), 8.0)).into()
        };
        let words = |s: &'a str, ink: Color| -> El<'a> { text(s).size(t.s(13.0)).color(ink).wrapping(Wrapping::WordOrGlyph).into() };
        if !sub.prompt.is_empty() {
            col = col.push(boxed("Asked", words(sub.prompt.as_str(), fade(t.foreground, 0.8))));
        }
        if sub.steps.is_empty() {
            col = col.push(note(t, if sub.status == polaris_core::model::SubStatus::Running { "Nothing has come from it yet." } else { "It left no steps behind." }));
        }
        let folder = self.workplace(thread);
        for (k, m) in sub.steps.iter().enumerate() {
            let step: El<'a> = match m {
                Message::Tool { name, summary, output, is_error, .. } => {
                    let (mark, ink) = match (output, is_error) {
                        (Some(_), true) => ("circle-alert", t.error_text),
                        (Some(_), false) => (crate::timeline::Action::of(name).icon(), t.muted_foreground),
                        (None, _) => ("loader", t.primary_text),
                    };
                    // A step that still runs is worded as the chat words it ("Running ls").
                    let said = if output.is_none() { crate::timeline::live_label(m, folder) } else { crate::timeline::label(name, summary, folder) };
                    let line = row![container(icon(mark, t.s(14.0), ink)).center(t.s(20.0)), text(said).size(t.s(12.0)).color(if *is_error { t.error_text } else { t.muted_foreground }).wrapping(Wrapping::WordOrGlyph).width(Length::Fill)]
                        .spacing(6);
                    container(line).padding([0, 4]).into()
                }
                Message::Thinking { text: thought } => container(words(thought.as_str(), fade(t.muted_foreground, 0.8))).padding([0, 8]).into(),
                Message::Assistant { text: said, .. } => {
                    let body: El<'a> = match self.sub_md.get(k).and_then(|c| c.as_ref()) {
                        Some(md) => iced::widget::markdown::view_with(md.items(), crate::chat::md_settings(t), &crate::chat::CopyViewer::new(t, self.copied.as_deref())),
                        None => words(said.as_str(), t.foreground),
                    };
                    container(body).padding([2, 8]).into()
                }
                Message::Error { text: why } => container(words(why.as_str(), t.error_text)).padding([2, 8]).into(),
                _ => space().height(0).into(),
            };
            col = col.push(step);
        }
        col.into()
    }

    /// The agents of this thread (each in its tab colour), the others in the project
    /// (working or recently active), adding one, and the briefing switch.
    pub(super) fn agents_view<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let mut col = Column::new().spacing(2);
        let line = |th: &'a Thread, title: String, dot: Color, running: bool, doing: Option<String>, me: bool, msg: Msg| -> El<'a> {
            let state = match (running, doing) {
                (true, Some(d)) => format!("working · {d}"),
                (true, None) => "working".to_owned(),
                (false, _) if me => "shown now".to_owned(),
                (false, _) => format!("idle · {}", ago(th.updated_at)),
            };
            let mark: El<'a> = if running {
                icon("loader-circle", t.s(12.0), dot).into()
            } else {
                container(space().width(7).height(7)).style(move |_| surface(dot, Color::TRANSPARENT, 99.0)).into()
            };
            let item = row![
                container(mark).center(t.s(16.0)),
                crate::popups::model_mark(t, th.provider, th.model.as_deref()),
                column![
                    fit(title, t.s(13.0)).font(uifont::medium()).color(fade(t.foreground, if me { 1.0 } else { 0.8 })).width(Length::Fill),
                    text(state).size(t.s(12.0)).color(if running { t.primary_text } else { fade(t.muted_foreground, 0.7) }).wrapping(Wrapping::WordOrGlyph),
                ]
                .spacing(2)
                .width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            quiet(container(item).padding([6, 10]).width(Length::Fill), (!me).then_some(msg), fade(t.accent, 0.6), 8.0).selected(me, t.accent, None).into()
        };
        let doing = |id: &str| self.live.get(id).map(|l| if l.thinking { "thinking".to_owned() } else { l.tool.clone().unwrap_or_else(|| "working".into()) });

        // This thread's agents.
        let crew = self.store.state.crew(&thread.id);
        col = col.push(sub(t, if crew.len() > 1 { "In this thread" } else { "This thread" }));
        for (i, a) in crew.iter().enumerate() {
            let running = self.running.contains_key(&a.id);
            let title = if crew.len() > 1 { crate::crew::agent_label(self.settings(), &crew, i) } else { a.provider.label().to_owned() };
            col = col.push(line(a, title, crate::theme::lane(t, i), running, doing(&a.id).filter(|_| running), a.id == thread.id, Msg::PickAgent(a.id.clone())));
        }
        col = col.push(sub(t, "Add to this thread"));
        col = col.push(container(self.add_agent_row(t, thread)).padding(Padding { top: 2.0, right: 8.0, bottom: 6.0, left: 8.0 }));

        // Other threads in the project.
        let others: Vec<_> = self.teammates(thread).into_iter().filter(|m| !crew.iter().any(|a| a.id == m.thread.id)).collect();
        if !others.is_empty() {
            col = col.push(sub(t, "Elsewhere in this project"));
            for m in others {
                // An added agent opens its own tab in its thread.
                let title = self.thread(self.store.state.lead_of(&m.thread.id)).map_or(m.thread.title.as_str(), |l| l.title.as_str());
                let title = if title.is_empty() { "New thread".to_owned() } else { title.to_owned() };
                let dot = if m.running { t.success } else { Color { a: 0.4, ..t.muted_foreground } };
                let msg = if m.thread.lead.is_some() { Msg::PickAgent(m.thread.id.clone()) } else { Msg::SelectThread(m.thread.id.clone()) };
                col = col.push(line(m.thread, title, dot, m.running, m.doing.clone(), false, msg));
            }
        }

        let st = self.settings();
        let briefing = row![
            container(icon(if st.team_briefing { "square-check" } else { "square" }, t.s(16.0), if st.team_briefing { t.primary_text } else { t.muted_foreground })).center(t.s(16.0)),
            text("Tell each agent what the others are doing").size(t.s(13.0)).color(fade(t.foreground, 0.8)).width(Length::Fill).wrapping(Wrapping::WordOrGlyph),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        col = col.push(container(ui::rule_of(fade(t.border, 0.6))).padding([6, 0]));
        col = col.push(quiet(container(briefing).padding([6, 10]).width(Length::Fill), Msg::Toggle(Flag::TeamBriefing), fade(t.accent, 0.6), 8.0));
        col.into()
    }

    pub(super) fn context_view<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let mut col = Column::new().spacing(10).padding([4, 8]);
        let (used, window) = thread.context.map(|c| (c.used, c.window)).unzip();
        let window = window.flatten();
        match used {
            Some(u) => {
                let (big, line) = match window {
                    Some(w) if w > 0 => (format!("{:.1}%", (100.0 * u as f64 / w as f64).min(100.0)), format!("{u} / {w} tokens")),
                    _ => (tokens_short(u), "tokens in context".to_owned()),
                };
                col = col.push(row![text(big).size(t.s(20.0)).font(uifont::semibold()), text(line).size(t.s(12.0)).color(t.muted_foreground)].spacing(8).align_y(Alignment::Center));
                if let Some(w) = window.filter(|w| *w > 0) {
                    let share = (u as f64 / w as f64).clamp(0.0, 1.0);
                    let ink = if share > 0.85 { t.error } else if share > 0.6 { t.warning } else { t.primary };
                    let filled = ((share * 1000.0) as u16).max(1);
                    let bar = row![
                        container(space().height(6)).width(Length::FillPortion(filled)).style(move |_| surface(ink, Color::TRANSPARENT, 3.0)),
                        container(space().height(6)).width(Length::FillPortion((1000 - filled).max(1))).style(move |_| surface(t.muted, Color::TRANSPARENT, 3.0)),
                    ]
                    .spacing(2);
                    col = col.push(bar);
                }
            }
            None => {
                // Every agent but this one says so, or can.
                let why = if thread.provider == polaris_core::model::ProviderKind::Antigravity {
                    "This agent does not report how full its context is."
                } else {
                    "Shown once the agent has said how full it is, with its next reply."
                };
                col = col.push(text(why).size(t.s(12.0)).color(t.muted_foreground).wrapping(Wrapping::WordOrGlyph));
            }
        }
        let fact = |k: &'static str, v: String| -> El<'a> {
            row![text(k).size(t.s(13.0)).color(t.muted_foreground).width(Length::Fill), text(v).size(t.s(13.0)).font(uifont::medium()).color(fade(t.foreground, 0.8)).wrapping(Wrapping::WordOrGlyph)].spacing(8).into()
        };
        if let Some(Some(rate)) = self.panel.cache_hit.get(&thread.id) {
            col = col.push(fact("Prompt cache hit rate", format!("{rate:.1}%")));
        }
        let users = thread.messages.iter().filter(|m| matches!(m, Message::User { .. })).count();
        let tools = thread.messages.iter().filter(|m| is_step(m)).count();
        let attachments: usize = thread.messages.iter().map(|m| if let Message::User { attachments, .. } = m { attachments.len() } else { 0 }).sum();
        let mut changed: Vec<&str> = thread.messages.iter().flat_map(|m| if let Message::Changes { files } = m { files.iter().map(|f| f.path.as_str()).collect() } else { vec![] }).collect();
        changed.sort_unstable();
        changed.dedup();
        // Counts as small tiles, two per row.
        let tile = |k: &'static str, v: String| -> El<'a> {
            container(column![text(v).size(t.s(14.0)).font(uifont::medium()), text(k).size(t.s(12.0)).color(t.muted_foreground).wrapping(Wrapping::None)].spacing(2))
                .padding([8, 10])
                .width(Length::FillPortion(1))
                .style(move |_| surface(t.muted, t.border, 10.0))
                .into()
        };
        col = col.push(ui::rule_of(fade(t.border, 0.6)));
        // By its nickname when it has one, with its own name after it.
        let (model, own) = (self.settings().model_label(thread.provider, thread.model.as_deref()), polaris_core::catalog::model_name(thread.provider, thread.model.as_deref()));
        col = col.push(fact("Model", if model == own { own } else { format!("{model} ({own})") }));
        col = col.push(fact("Reasoning", thread.reasoning_label()));
        let back = polaris_core::marks::start(thread).is_some();
        col = col.push(fact("Session", if back { "from an earlier point".into() } else if thread.session_id.is_some() { "continues".into() } else { "new".into() }));
        if thread.seed.is_some() && !back {
            col = col.push(fact("Summary carried", "yes".into()));
        }
        col = col.push(row![tile("Your messages", users.to_string()), tile("Tool calls", tools.to_string())].spacing(8));
        let mut last = row![tile("Files changed", changed.len().to_string())].spacing(8);
        last = last.push(if attachments > 0 { tile("Attachments", attachments.to_string()) } else { space().width(Length::FillPortion(1)).into() });
        col = col.push(last);
        let running = self.running.contains_key(&thread.id);
        col = col.push(ui::btn("New chat with fresh context").icon("refresh-cw").small().on_maybe((!running).then_some(Msg::FreshOpen)).el(t));
        col.into()
    }

    /// Every command and tool call of the thread, newest first, updating as the agent works.
    pub(super) fn activity_view<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let steps: Vec<(usize, &Message)> = thread.messages.iter().enumerate().filter(|(_, m)| is_step(m)).collect();
        if steps.is_empty() {
            return note(t, "Commands the agent runs show up here as they happen.");
        }
        let running = self.running.contains_key(&thread.id);
        let is_failed = |m: &Message| matches!(m, Message::Tool { is_error: true, output: Some(_), .. });
        let failed = steps.iter().filter(|(_, m)| is_failed(m)).count();
        let done = steps.iter().filter(|(_, m)| matches!(m, Message::Tool { is_error: false, output: Some(_), .. })).count();
        let mut col = Column::new().spacing(2);
        // A summary line, with a switch to only the failures when there are any.
        let count = |words: String, ink: Color| text(words).size(t.s(12.0)).font(uifont::medium()).color(ink).wrapping(Wrapping::None);
        let mut summary = row![count(format!("{done} done"), t.muted_foreground)].spacing(8).align_y(Alignment::Center);
        if failed > 0 {
            summary = summary.push(count(format!("{failed} failed"), t.error_text));
        }
        let pending = steps.len() - done - failed;
        if pending > 0 && running {
            summary = summary.push(count(format!("{pending} running"), t.primary_text));
        }
        summary = summary.push(space::horizontal());
        if failed > 0 {
            let on = self.panel.failed_only;
            let face = row![icon("filter", t.s(12.0), if on { t.error_text } else { t.muted_foreground }), text("Failed only").size(t.s(12.0)).color(if on { t.foreground } else { t.muted_foreground })].spacing(4).align_y(Alignment::Center);
            summary = summary.push(quiet(container(face).center_y(t.s(24.0)).padding([0, 8]), Msg::Panel(PanelMsg::FailedOnly), fade(t.accent, 0.6), 8.0).selected(on, t.accent, None));
        }
        col = col.push(container(summary).center_y(t.s(28.0)).padding([0, 8]));
        let failed_only = self.panel.failed_only && failed > 0;
        for (i, m) in steps.iter().rev().filter(|(_, m)| !failed_only || is_failed(m)).take(STEPS) {
            let Message::Tool { name, summary, output, is_error, .. } = m else { continue };
            let (ic, ink) = match (output, is_error) {
                (None, _) if running => ("loader-circle", t.primary_text),
                (None, _) => ("circle-dashed", t.muted_foreground),
                (Some(_), true) => ("circle-x", t.error),
                (Some(_), false) => ("circle-check", t.success),
            };
            let key = (thread.id.clone(), STEP_KEY + i);
            let open = self.expanded.contains(&key);
            // Opened, it says all that the tool was given.
            let given = if open { crate::timeline::given(summary) } else { polaris_core::unseen::line(summary, 160) };
            let mut words = column![
                row![fit(name.as_str(), t.s(13.0)).font(uifont::medium()).color(fade(t.foreground, 0.8)).width(Length::Fill), icon(ic, t.s(14.0), ink)].spacing(6).align_y(Alignment::Center),
                text(given).size(t.s(12.0)).font(uifont::code_font()).color(fade(t.muted_foreground, 0.8)).wrapping(Wrapping::WordOrGlyph),
            ]
            .spacing(2)
            .width(Length::Fill);
            if open {
                let out = output.as_deref().unwrap_or("Still running.");
                let shown: String = out.chars().take(1500).collect();
                let more = if out.chars().count() > 1500 { "\n…" } else { "" };
                words = words.push(
                    container(text(format!("{}{more}", shown.trim_end())).size(t.s(12.0)).font(uifont::code_font()).color(t.muted_foreground).wrapping(Wrapping::WordOrGlyph))
                        .padding(8)
                        .width(Length::Fill)
                        .style(move |_| surface(t.muted, t.border, 8.0)),
                );
            }
            let item = row![container(icon(crate::view::tool_icon(name), t.s(14.0), t.muted_foreground)).center_x(t.s(16.0)).padding(Padding { top: 2.0, ..Padding::ZERO }), words].spacing(8);
            col = col.push(quiet(container(item).padding([6, 8]).width(Length::Fill), Msg::ToggleWork(thread.id.clone(), STEP_KEY + i), fade(t.accent, 0.6), 8.0));
        }
        if steps.len() > STEPS && !failed_only {
            col = col.push(note(t, &format!("{} earlier steps are in the chat.", steps.len() - STEPS)));
        }
        col.into()
    }
}
