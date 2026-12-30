//! The strips over the composer: what waits for the user, tasks and queued messages.

use super::*;
use iced::widget::column;

/// The answers to a request for leave that stand in its menu, not as buttons of their own.
pub fn in_approval_menu(decision: polaris_core::provider::Decision) -> bool {
    use polaris_core::provider::Decision;
    !matches!(decision, Decision::Decline | Decision::Approve)
}

/// The mark before a step of the agent's list of steps (`ComposerTasksContent`).
pub(super) fn task_mark(status: polaris_core::todo::Status) -> &'static str {
    use polaris_core::todo::Status;
    match status {
        Status::Completed => "check",
        Status::Running => "circle-dot",
        Status::Pending => "circle",
    }
}

/// What the end of a step's line says: how long the step took, or that it is worked on.
pub(super) fn task_time(took_ms: Option<u64>, status: polaris_core::todo::Status) -> String {
    match (took_ms, status) {
        (Some(ms), _) => polaris_core::todo::took(ms),
        (None, polaris_core::todo::Status::Running) => "now".to_owned(),
        (None, _) => String::new(),
    }
}

/// The strip a notice stands in on the composer's top edge (`ComposerBanner.Surface`).
pub(crate) fn banner_strip<'a>(t: Tokens, words: El<'a>) -> El<'a> {
    let bg = Color { a: t.card.a * 0.8, ..t.card };
    let edge = if t.dark { Color { a: 0.07, ..Color::WHITE } } else { t.border };
    let strip = container(words).center_y(t.s(32.0)).padding([0, 4]).width(Length::Fill).style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border { color: crate::theme::edge(t.background, edge), width: 1.0, radius: iced::border::top(16.0) },
        ..Default::default()
    });
    container(strip).padding([0, 22]).into()
}

/// [`banner_strip`] for more than one line.
pub(crate) fn banner_sheet<'a>(t: Tokens, all: El<'a>) -> El<'a> {
    let bg = Color { a: t.card.a * 0.8, ..t.card };
    let edge = if t.dark { Color { a: 0.07, ..Color::WHITE } } else { t.border };
    let sheet = container(all).padding(Padding { top: 2.0, right: 4.0, bottom: 4.0, left: 4.0 }).width(Length::Fill).style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border { color: crate::theme::edge(t.background, edge), width: 1.0, radius: iced::border::top(16.0) },
        ..Default::default()
    });
    container(sheet).padding([0, 22]).into()
}

impl App {
    /// A notice on the composer's top edge (`ComposerBanner.tsx`): icon, what is the matter, a
    /// quieter half sentence, and what to do about it.
    pub(crate) fn banner<'a>(&self, t: Tokens, name: &str, ink: Color, title: String, note: String, action: Option<El<'a>>) -> El<'a> {
        let mut words = row![container(icon(name, t.s(12.0), ink)).center_x(t.s(28.0)), text(title).size(t.s(12.0)).font(uifont::medium()).color(t.foreground)].spacing(4).align_y(Alignment::Center);
        if !note.is_empty() {
            words = words.push(text("·").size(t.s(12.0)).color(fade(t.muted_foreground, 0.4))).push(fit(note, t.s(12.0)).color(t.muted_foreground).width(Length::Fill));
        } else {
            words = words.push(space().width(Length::Fill));
        }
        if let Some(action) = action {
            words = words.push(action);
        }
        // The pet stands on this edge, at its right end: the button keeps clear of its feet.
        words = words.push(space().width(if self.pet_perches() { t.s(58.0) } else { 0.0 }));
        banner_strip(t, words.into())
    }

    /// "Plan ready" on the composer's top edge (`ComposerPlanFollowUpBanner.tsx`): the plan
    /// that waits for the user's word, by its title.
    pub(super) fn plan_banner<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
        let plan = self.plan_follow_up(thread)?;
        // The icon's column is there and empty, as in the Electron app.
        let mut words = row![space().width(t.s(28.0)), text("Plan ready").size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground).wrapping(Wrapping::None)].spacing(4).align_y(Alignment::Center);
        words = match polaris_core::plan::title(&plan.markdown) {
            Some(title) => words.push(fit(title, t.s(12.0)).color(fade(t.foreground, 0.85)).width(Length::Fill)),
            None => words.push(space().width(Length::Fill)),
        };
        // The pet stands on this edge, at its right end: the title keeps clear of its feet.
        words = words.push(space().width(if self.pet_perches() { t.s(58.0) } else { 0.0 }));
        Some(banner_strip(t, words.into()))
    }

    /// The agent's list of steps on the composer's top edge while its turn runs
    /// (`ComposerTasksBadge.tsx`): a line that names the step worked on and counts those done.
    /// A click unfolds the whole list, with how long each step took. `width`: the chat column's.
    pub(super) fn tasks_banner<'a>(&'a self, t: Tokens, thread: &'a Thread, running: bool, width: f32) -> Option<El<'a>> {
        use polaris_core::todo::{MAX_SEGMENTS, Status};
        let list = self.todos.get(&thread.id).filter(|_| running)?;
        let progress = list.progress()?;
        let steps = list.steps();
        let open = self.tasks_open.as_deref() == Some(thread.id.as_str());
        let (muted, size) = (t.muted_foreground, t.s(12.0));
        let title = row![
            container(icon("list-todo", size, muted)).center_x(t.s(28.0)),
            text("Tasks").size(size).color(muted).wrapping(Wrapping::None),
            fit(progress.step, size).font(uifont::medium()).color(fade(t.foreground, 0.8)).width(Length::Fill),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .width(Length::Fill);
        let said = format!("{}/{}", progress.done, progress.total);
        // As wide as the icon's column at least (`ComposerBanner.Count`).
        let short = said.len() <= 4;
        let count = text(said).size(size).font(uifont::medium()).color(if progress.done >= progress.total { t.success } else { muted }).wrapping(Wrapping::None);
        let mut actions = row![if short { container(count).center_x(t.s(28.0)) } else { container(count) }].spacing(4).align_y(Alignment::Center);
        // A bar for each step, where there is room for them and they are few enough to tell
        // apart (`TaskSegments`, from 560 px of strip).
        if (2..=MAX_SEGMENTS).contains(&steps.len()) && width - t.s(44.0) >= t.s(560.0) {
            let bars = steps.iter().map(|step| -> El<'a> {
                let ink = match step.status {
                    Status::Completed => t.success,
                    Status::Running => t.primary,
                    Status::Pending => fade(muted, 0.25),
                };
                container(space()).width(Length::Fill).height(3).style(move |_| surface(ink, Color::TRANSPARENT, 1.5)).into()
            });
            actions = actions.push(Row::with_children(bars).spacing(2).width(t.s(80.0)).align_y(Alignment::Center));
        }
        actions = actions.push(container(icon(if open { "chevron-down" } else { "chevron-up" }, t.s(14.0), muted)).center(t.s(24.0)));
        // The pet stands on the topmost strip's edge, at its right end: the count keeps clear
        // of its feet.
        let feet = space().width(if self.pet_perches() && thread.queued.is_empty() { t.s(58.0) } else { 0.0 });
        let head = quiet(container(row![title, actions, feet].spacing(4).align_y(Alignment::Center)).center_y(t.s(24.0)).width(Length::Fill), Msg::ToggleTasks, Color::TRANSPARENT, 6.0);
        let mut all = Column::new().push(head);
        if open {
            // `max-h-[min(24rem,40dvh)]`: a long list scrolls, and its rows then keep clear of
            // the scrollbar.
            let most = t.s(384.0).min(self.window.height * 0.4);
            let scrolls = steps.len() as f32 * t.s(25.0) > most;
            let mut rows = Column::new().spacing(1);
            for step in steps {
                let (ink, words) = match step.status {
                    Status::Completed => (t.success, fade(muted, 0.55)),
                    Status::Running => (t.primary, fade(t.foreground, 0.9)),
                    Status::Pending => (fade(muted, 0.4), fade(muted, 0.7)),
                };
                let line = row![
                    container(icon(task_mark(step.status), size, ink)).center_x(t.s(28.0)).center_y(t.s(16.0)),
                    text(step.text.as_str()).size(size).line_height(16.0 / 12.0).color(words).width(Length::Fill).wrapping(Wrapping::WordOrGlyph),
                    container(text(task_time(step.took_ms, step.status)).size(t.s(10.0)).line_height(1.6).color(fade(muted, 0.45)).wrapping(Wrapping::None)).width(t.s(48.0)).align_x(Alignment::End),
                ]
                .spacing(4);
                rows = rows.push(container(line).padding(Padding { top: 4.0, right: if scrolls { 16.0 } else { 8.0 }, bottom: 4.0, left: 0.0 }).width(Length::Fill));
            }
            let bar = iced::widget::scrollable::Scrollbar::new().width(4).scroller_width(4);
            all = all.push(container(iced::widget::scrollable(rows).direction(iced::widget::scrollable::Direction::Vertical(bar)).height(Length::Shrink)).max_height(most));
        }
        let bg = Color { a: t.card.a * 0.8, ..t.card };
        let edge = if t.dark { Color { a: 0.07, ..Color::WHITE } } else { t.border };
        // The folded line stands a little higher than a notice does (`density="comfortable"`).
        let pad = if open { 4.0 } else { 5.0 };
        let strip = container(all).padding(Padding { top: pad, right: 4.0, bottom: pad, left: 4.0 }).width(Length::Fill).style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border { color: crate::theme::edge(t.background, edge), width: 1.0, radius: iced::border::top(16.0) },
            ..Default::default()
        });
        Some(container(strip).padding([0, 22]).into())
    }

    /// The messages that wait behind the running turn, on the composer's top edge
    /// (`QueuedRunsControl.tsx`): a header that folds the list, and for each message what it
    /// says, with buttons to rewrite it in the composer, to steer with it now, and to drop it. The grip
    /// at its left drags it to another place in line.
    pub(super) fn queue_banner<'a>(&'a self, t: Tokens, thread: &'a Thread, running: bool) -> Option<El<'a>> {
        if thread.queued.is_empty() {
            return None;
        }
        let muted = t.muted_foreground;
        let editing = self.queue_edit.as_ref().filter(|e| e.thread_id == thread.id).map(|e| e.index);
        let small = |s: &'static str, ink: Color| text(s).size(t.s(12.0)).color(ink);
        let mut title = row![container(icon("list-ordered", t.s(12.0), muted)).center_x(t.s(28.0)), small("Queued", muted)].spacing(4).align_y(Alignment::Center);
        // Not in the Electron app's list: why nothing goes, and what makes it go on.
        if self.scripts.holds(&thread.id) {
            title = title.push(small("·", fade(muted, 0.4))).push(small("Goes when the worktree is set up", muted));
        } else if thread.queue_held && !running {
            title = title.push(small("·", fade(muted, 0.4))).push(small("Paused: the round button resumes", muted));
        }
        let count = container(text(thread.queued.len().to_string()).size(t.s(12.0)).font(uifont::medium()).color(muted)).center_x(t.s(28.0));
        let fold = container(icon(if self.queue_open { "chevron-down" } else { "chevron-up" }, t.s(14.0), muted)).center(t.s(24.0));
        // The pet stands on this edge, at its right end: the count keeps clear of its feet.
        let feet = space().width(if self.pet_perches() { t.s(58.0) } else { 0.0 });
        let head = quiet(container(row![title, space::horizontal(), count, fold, feet].align_y(Alignment::Center)).center_y(t.s(28.0)).width(Length::Fill), Msg::Queue(QueueMsg::Toggle), Color::TRANSPARENT, 6.0);
        let mut list = Column::new().push(head);
        if self.queue_open {
            let last = thread.queued.len() - 1;
            // The bar of a list that scrolls keeps off the buttons.
            let scrolls = last >= 5;
            let mut rows = Column::new().spacing(1);
            for (i, q) in thread.queued.iter().enumerate() {
                let says = polaris_core::queue::preview(q);
                let more: String = says.chars().take(400).collect();
                let words = ui::tip(t, fit(says, t.s(12.0)).color(fade(t.foreground, 0.8)).width(Length::Fill), more, None, Position::Top);
                let actions: El<'a> = if editing == Some(i) {
                    ui::btn("Cancel").ghost().small().on(Msg::Queue(QueueMsg::CancelEdit)).el(t)
                } else {
                    let steer = ui::btn("Steer").icon("corner-up-right").ghost().small().on_maybe(running.then_some(Msg::Queue(QueueMsg::Steer(i)))).el(t);
                    row![
                        IconBtn::new("pencil").small().on(editing.is_none().then_some(Msg::Queue(QueueMsg::Edit(i)))).el(t, "Edit in the composer", if i == last { keys::hint(Action::EditQueued) } else { None }, Position::Top),
                        ui::tip(t, steer, if running { "Send as a steer instead" } else { "There is no active run to steer" }, if running && i == 0 { keys::hint(Action::SteerQueued) } else { None }, Position::Top),
                        IconBtn::new("x").small().on(Msg::Queue(QueueMsg::Remove(i))).el(t, "Remove from queue", None, Position::Top),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center)
                    .into()
                };
                // Held by its grip, a message can be dragged to another place in line.
                let grip = container(icon("grip-vertical", t.s(14.0), fade(muted, 0.7))).center_x(t.s(GRIP));
                let line = row![grip, words, actions, space().width(if scrolls { 6.0 } else { 0.0 })].spacing(4).align_y(Alignment::Center);
                let lit = editing == Some(i);
                rows = rows.push(container(line).center_y(t.s(24.0)).width(Length::Fill).style(move |_| if lit { surface(t.accent, Color::TRANSPARENT, 4.0) } else { container::Style::default() }));
            }
            let line = crate::reorder::Line { down: true, grip: f32::INFINITY, side: t.s(GRIP), inset: Padding::ZERO, radius: 4.0, ink: t.primary };
            let rows = crate::reorder::reorder(rows, polaris_core::queue::keys(&thread.queued), line, |held, other, after| Msg::Queue(QueueMsg::Move(held, other, after)));
            // `max-h-32`: more than five scroll.
            let bar = iced::widget::scrollable::Scrollbar::new().width(4).scroller_width(4);
            list = list.push(container(iced::widget::scrollable(rows).direction(iced::widget::scrollable::Direction::Vertical(bar)).height(Length::Shrink)).max_height(t.s(128.0)));
        }
        Some(banner_sheet(t, list.into()))
    }

    /// What the agent waits for leave to do (`ComposerPendingApprovalPanel` and its actions):
    /// what kind of leave, the thing itself, and the answers. The first of several is shown.
    pub(super) fn approval_banner<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
        use polaris_core::provider::{AskKind, Decision};
        let ask = self.approval_ask(&thread.id)?;
        let waiting = self.asks.get(&thread.id)?.iter().filter(|a| a.kind != AskKind::Questions).count();
        // Answered, and the agent has not gone on yet: the buttons rest.
        let resting = self.is_answered(&thread.id, &ask.id);
        let say = |decision: Decision| (!resting).then(|| Msg::Answer(thread.id.clone(), ask.id.clone(), decision));
        let mut head = row![text(ask.kind.label()).size(t.s(11.0)).font(uifont::medium()).color(t.warning_text)].spacing(8).align_y(Alignment::Center);
        // An app is asked for in words, and by its name. What a helper of the agent's asks says so.
        let app = ask.kind == AskKind::App;
        let about: Vec<&str> = app.then_some(ask.tool.as_str()).into_iter().chain(thread.asked_by(ask)).collect();
        if !about.is_empty() {
            head = head.push(fit(unseen::written_out(&about.join(" · ")).into_owned(), t.s(11.0)).color(t.muted_foreground).width(Length::Fill));
        } else if waiting > 1 {
            head = head.push(space::horizontal());
        }
        if waiting > 1 {
            head = head.push(text(format!("1/{waiting}")).size(t.s(11.0)).color(t.muted_foreground));
        }
        // The composer's surface with a wash and an edge of the warning color.
        let bg = crate::theme::mix_pub(Color { a: 1.0, ..t.card }, t.warning, 0.08);
        let bg = Color { a: t.popover.a, ..bg };
        // The thing itself, whole: it scrolls rather than being cut. Twice as much of it is in
        // sight as in the Electron app (`max-h-20`), and that there is more shows.
        let detail = if ask.detail.is_empty() { ask.kind.label() } else { ask.detail.as_str() };
        let hides = unseen::holds(detail);
        // Signs that nobody sees could make it read as something else: they are written out.
        let spans = unseen::pieces(detail).into_iter().map(|(piece, hidden)| iced::widget::span::<(), iced::Font>(piece).color_maybe(hidden.then_some(t.error_text)));
        let detail = iced::widget::rich_text(spans.collect::<Vec<_>>()).size(t.s(12.0)).color(t.foreground).wrapping(Wrapping::WordOrGlyph);
        let detail = detail.font(if app { uifont::current() } else { uifont::code_font() });
        let detail = container(detail).padding(Padding { right: 12.0, ..Padding::ZERO });
        let detail = container(smooth_whole(t, detail, key_of(&("approval", &ask.id)), bg)).max_height(t.s(160.0).min(self.window.height * 0.3));
        let mut words = column![head, detail].spacing(4).width(Length::Fill);
        if hides {
            words = words.push(text("Has hidden characters, written out in red.").size(t.s(11.0)).color(t.error_text));
        }
        let open = self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Approval);
        // The answers the request can take (`ComposerPendingApprovalActions.tsx`): declining
        // and approving are buttons, the others stand in the menu beside them.
        let offers = ask.offered();
        let mut actions = row![].spacing(6).align_y(Alignment::Center);
        for offer in offers.iter().filter(|offer| !in_approval_menu(offer.decision)) {
            let mut button = ui::btn(offer.label.clone()).small().on_maybe(say(offer.decision));
            if offer.decision == Decision::Approve {
                button = button.primary();
            }
            if !offer.warning.is_empty() {
                button = button.icon("triangle-alert");
            }
            actions = actions.push(ui::tip(t, button.el(t), offer.warning.clone(), None, Position::Top));
        }
        if offers.iter().any(|offer| in_approval_menu(offer.decision)) {
            // With its menu open the button needs no hint, which would lie over the menu.
            let more = IconBtn::new("ellipsis").small().active(open).on((!resting).then_some(Msg::OpenPopup(PopupKind::Approval))).el(t, if open { "" } else { "More approval options" }, None, Position::Top);
            actions = actions.push(crate::anim::probe(more, |r| Msg::PillAt(PopupKind::Approval, r)));
        }
        let shield = container(icon("shield", t.s(16.0), t.warning_text)).center_x(t.s(28.0)).padding(Padding { top: 2.0, ..Padding::ZERO });
        let line = row![shield, words, actions].spacing(8).align_y(Alignment::Center);
        let strip = container(line).padding(12).width(Length::Fill).style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border { color: fade(t.warning, 0.28), width: 1.0, radius: iced::border::top(16.0) },
            ..Default::default()
        });
        Some(container(strip).padding([0, 22]).into())
    }

    /// The questions an agent has for the user (`ComposerPendingUserInputPanel.tsx`), one at a
    /// time: a header that folds the question away, the question, and its options to pick
    /// from, each with the digit that picks it. The composer under it takes an answer in the
    /// user's own words, which then counts in place of the options.
    pub(super) fn question_banner<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
        let (ask, state) = self.question_of(&thread.id)?;
        let at = state.draft.at(&ask.questions);
        let q = ask.questions.get(at)?;
        let muted = t.muted_foreground;
        let folded = state.folded == Some(at);
        // The answers went, and the agent has not gone on yet: the options rest.
        let resting = self.is_answered(&thread.id, &ask.id);
        let by = thread.asked_by(ask).map_or_else(String::new, |by| format!(" · {by}"));
        let mut title = row![space().width(t.s(28.0)), text(unseen::written_out(&format!("{}{by}", q.header)).into_owned()).size(t.s(12.0)).font(uifont::medium()).color(muted).wrapping(Wrapping::None)].spacing(4).align_y(Alignment::Center);
        title = match folded {
            true => title.push(fit(unseen::written_out(&q.question).into_owned(), t.s(12.0)).color(muted).width(Length::Fill)),
            false => title.push(space::horizontal()),
        };
        if ask.questions.len() > 1 {
            title = title.push(text(format!("{}/{}", at + 1, ask.questions.len())).size(t.s(10.0)).font(uifont::medium()).color(muted));
        }
        title = title.push(container(icon(if folded { "chevron-up" } else { "chevron-down" }, t.s(14.0), muted)).center(t.s(24.0)));
        if ask.later {
            let dismiss = Msg::Question(QuestionMsg::Dismiss(ask.id.clone()));
            title = title.push(IconBtn::new("x").small().on(dismiss).el(t, "Dismiss question without answering", None, Position::Top));
        }
        // The pet stands on this edge, at its right end: the fold keeps clear of its feet.
        title = title.push(space().width(if self.pet_perches() { t.s(58.0) } else { 0.0 }));
        let head = quiet(container(title).center_y(t.s(24.0)).width(Length::Fill), Msg::Question(QuestionMsg::Fold), Color::TRANSPARENT, 6.0);
        let mut list = Column::new().push(head);
        if !folded {
            let mut body = column![text(unseen::written_out(&q.question)).size(t.s(14.0)).color(fade(t.foreground, 0.85)).wrapping(Wrapping::WordOrGlyph)];
            if q.multi {
                body = body.push(container(text("Select one or more options.").size(t.s(12.0)).color(muted)).padding(Padding { top: 4.0, ..Padding::ZERO }));
            }
            // Words in the composer are the answer: then no option counts as picked. Not so
            // where only an option can be the answer.
            let own = !q.choices_only && !self.words_of(thread).text().trim().is_empty();
            let picked = state.draft.picked(at);
            let mut options = Column::new().spacing(2);
            for (i, o) in q.options.iter().enumerate() {
                let on = !own && picked.contains(&o.label);
                let ink = if on { t.foreground } else { fade(t.foreground, 0.85) };
                let mut words = column![text(unseen::written_out(&o.label)).size(t.s(14.0)).font(uifont::medium()).color(ink).wrapping(Wrapping::WordOrGlyph)].spacing(2).width(Length::Fill);
                if !o.description.is_empty() && o.description != o.label {
                    words = words.push(text(unseen::written_out(&o.description)).size(t.s(11.0)).color(muted).wrapping(Wrapping::WordOrGlyph));
                }
                // Picked: a check. Else the digit that picks it, for the first nine.
                let mark: El<'a> = match (on, i < 9) {
                    (true, _) => container(icon("check", t.s(14.0), t.primary)).center_y(t.s(20.0)).into(),
                    (false, true) => container(text((i + 1).to_string()).size(t.s(10.0)).font(uifont::medium()).color(muted)).center(t.s(20.0)).into(),
                    (false, false) => space().width(0).into(),
                };
                let line = container(row![words, mark].spacing(8).align_y(Alignment::Center)).padding([8, 10]).width(Length::Fill);
                let pick = (!resting).then(|| Msg::Question(QuestionMsg::Pick(ask.id.clone(), i)));
                options = options.push(quiet(line, pick, fade(t.muted, 0.3), 6.0).selected(on, fade(t.muted, 0.55), None));
            }
            body = body.push(container(options).padding(Padding { top: 8.0, ..Padding::ZERO }).width(Length::Fill));
            let body = container(body).padding(Padding { top: 0.0, right: 4.0, bottom: 4.0, left: t.s(32.0) }).width(Length::Fill);
            // `max-h-[min(24rem,40dvh)]`: a long list of options scrolls.
            list = list.push(container(smooth_fit(t, body, key_of(&("question", &ask.id, at)))).max_height(t.s(384.0).min(self.window.height * 0.4)));
        }
        let bg = Color { a: t.card.a * 0.8, ..t.card };
        let edge = if t.dark { Color { a: 0.07, ..Color::WHITE } } else { t.border };
        let strip = container(list).padding(4).width(Length::Fill).style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border { color: crate::theme::edge(t.background, edge), width: 1.0, radius: iced::border::top(16.0) },
            ..Default::default()
        });
        Some(container(strip).padding([0, 22]).into())
    }

    /// Over the composer of a settled or snoozed thread: that it is put away, and how to get it back.
    pub(super) fn put_away_banner<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
        let lead = self.store.state.lead_of(&thread.id).to_owned();
        let th = self.thread(&lead)?;
        let action = |label: &'static str, msg: Msg| ui::btn(label).ghost().small().on(msg).el(t);
        use polaris_core::settle::Place;
        match self.place(th, now_secs()) {
            Place::Settled => Some(self.banner(t, "check", t.muted_foreground, "This thread is settled".into(), "Send a message to unsettle".into(), Some(action("Un-settle", Msg::Settle(lead, false))))),
            Place::Snoozed => Some(self.banner(t, "clock", t.muted_foreground, "This thread is snoozed".into(), "Send a message to wake".into(), Some(action("Wake", Msg::Wake(lead))))),
            Place::Active => None,
        }
    }
}
