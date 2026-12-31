//! What was said and done in a thread, row by row.

use super::*;
use iced::widget::column;

/// A work-log line's words: 14 px on a 22.75 px line (`text-sm leading-relaxed`).
pub(super) const LOG_LINE: f32 = 1.625;

/// Offset that keeps thinking-line toggles apart from the step groups' in `expanded`.
pub(super) const THINK_KEY: usize = 1_000_000;

/// Offset for an opened tool call in `expanded` (2_000_000 is the panel's steps, 3_000_000 a
/// turn's fold: `timeline::TURN_KEY`).
pub(super) const TOOL_KEY: usize = 4_000_000;

/// "Edit from here" under a prompt: the thread goes back to before it (`rewind.rs`). While a
/// turn runs it is there and does nothing, as the Electron app's disabled button.
pub(super) fn edit_mini<'a>(t: Tokens, thread_id: &str, idx: usize, free: bool) -> El<'a> {
    if free {
        return mini(t, "undo-2", "Edit from here", t.muted_foreground, Msg::Rewind(crate::rewind::RewindMsg::Ask(thread_id.to_owned(), idx)));
    }
    ui::tip(t, container(icon("undo-2", t.s(12.0), fade(t.muted_foreground, 0.64))).center(t.s(24.0)), "Edit from here", None, Position::Top)
}

/// A time of day as the timeline shows it: "5:50 PM", or as the settings have it.
pub(crate) fn clock(at: u64, offset: i64) -> String {
    polaris_core::clock::time(at.saturating_add_signed(offset))
}

/// When a message was sent, as its footer shows it.
pub(super) fn time_of<'a>(t: Tokens, at: u64, offset: i64) -> El<'a> {
    text(clock(at, offset)).size(t.s(12.0)).line_height(16.0 / 12.0).color(t.muted_foreground).into()
}

/// `content` with `actions` in a 24 px row under it that only shows while the pointer is over
/// either (the web's hover-revealed message actions). The row keeps its place when hidden.
pub(super) fn with_actions<'a>(content: impl Into<El<'a>>, actions: El<'a>, gap: f32, right: bool) -> El<'a> {
    let base = column![content.into(), space().height(gap + 24.0)];
    let mut shown = container(actions).width(Length::Fill).height(Length::Fill).align_y(Alignment::End);
    if right {
        shown = shown.align_x(Alignment::End);
    }
    iced::widget::hover(base, shown)
}

/// A line across the timeline with a word in its middle (`TimelineSystemDivider.tsx`): what
/// happened to the conversation at this point. `more` stands after the word. With `open`, the
/// word is a button.
pub(super) fn divider<'a>(t: Tokens, name: &str, ink: Color, label: &'a str, more: Option<El<'a>>, hint: &'a str, open: Option<Msg>) -> El<'a> {
    let line = fade(t.border, 0.7);
    let words = row![icon(name, t.s(12.0), ink), small(t, label, ink).font(uifont::medium())].push(more).spacing(6).align_y(Alignment::Center);
    let middle: El<'a> = match open {
        Some(msg) => {
            let pill = container(words).padding([4, 10]).style(move |_| surface(Color::TRANSPARENT, crate::theme::edge(t.background, line), 99.0));
            ui::tip(t, quiet(pill, msg, t.muted, 99.0), hint, None, Position::Top)
        }
        None => container(words).padding([4, 8]).into(),
    };
    container(row![ui::rule_of(line), middle, ui::rule_of(line)].spacing(8).align_y(Alignment::Center)).padding([8, 0]).width(Length::Fill).into()
}

/// An agent's name in its own colour (`providerTextColorClassName`).
pub(super) fn agent_ink(t: Tokens, p: ProviderKind) -> Color {
    match p {
        ProviderKind::Claude => crate::pages::CLAUDE,
        ProviderKind::Antigravity => Color::from_rgb8(0x5b, 0x87, 0xbf),
        ProviderKind::Acp => t.muted_foreground,
        _ => t.foreground,
    }
}

/// Where the user stopped a turn (`V2LifecycleRow.tsx`). `early`: before anything had come.
pub(super) fn stopped_divider<'a>(t: Tokens, early: bool) -> El<'a> {
    let how = if early { "·\u{a0}Run interrupted before provider start" } else { "·\u{a0}Run interrupted by user" };
    divider(t, "x", t.error, "Run interrupted", Some(small(t, how, fade(t.error, 0.7)).into()), "", None)
}

/// "Steer" over a message sent to steer the running turn (`UserMessageIntentMarker` in
/// `MessagesTimeline.tsx`): at the right, an arrow and the word.
pub(super) fn steer_mark<'a>(t: Tokens) -> El<'a> {
    let words = row![icon("redo-2", t.s(12.0), t.muted_foreground), text("Steer").size(t.s(12.0)).line_height(1.0).color(t.muted_foreground)].spacing(4).align_y(Alignment::Center);
    let mark = ui::tip(t, words, "Steered the active turn", None, Position::Top);
    container(mark).width(Length::Fill).align_x(Alignment::End).padding(Padding { right: 4.0, ..Padding::ZERO }).into()
}

/// One line of the work log (`WorkLogLine` in `WorkLog.tsx`): an icon in a 24 px slot, 6 px, then
/// what happened. The icon keeps to the first line of words that wrap.
pub(super) fn log_line<'a>(t: Tokens, lead: impl Into<El<'a>>, label: impl Into<El<'a>>) -> Row<'a, Msg> {
    row![container(lead).center_x(t.s(24.0)).center_y(t.s(24.0)), label.into()].spacing(6).align_y(Alignment::Start)
}

/// The words of a work-log line, in whatever colour their place gives them. Long ones go on to
/// the next lines instead of being cut.
pub(super) fn log_text<'a>(t: Tokens, words: impl Into<String>) -> iced::widget::Text<'a> {
    text(words.into()).size(t.s(BODY)).line_height(LOG_LINE).wrapping(Wrapping::WordOrGlyph)
}

/// What keeps a 22.75 px line of words in the middle of its 24 px row.
pub(super) const LOG_PAD: Padding = Padding { top: 0.6, bottom: 0.6, left: 0.0, right: 0.0 };

/// The label of a work-log line in the quiet colour, as wide as its place.
pub(super) fn log_words<'a>(t: Tokens, words: impl Into<String>, color: Color) -> El<'a> {
    container(log_text(t, words).color(color).width(Length::Fill)).padding(LOG_PAD).width(Length::Fill).into()
}

/// The fill behind selected text (`::selection`: `--primary-selection`, the primary at 28 %).
pub(super) fn mark(t: Tokens) -> Color {
    fade(t.primary, 0.28)
}

/// The mark at the end of a row that opens (`WorkEntryLogRow`): 12 px in a 16 px slot.
pub(super) fn chevron<'a>(t: Tokens, open: bool) -> El<'a> {
    container(icon(if open { "chevron-down" } else { "chevron-right" }, t.s(12.0), fade(t.muted_foreground, 0.7))).center_x(t.s(16.0)).center_y(t.s(24.0)).into()
}

/// What the user answered, if this step asked them something.
pub(super) fn answers_to<'a>(thread: &'a Thread, m: &Message) -> Option<&'a Answered> {
    let Message::Tool { id, .. } = m else { return None };
    thread.answered.iter().find(|a| a.id == *id)
}

/// The words of a step that asked the user something: what it asked and, brighter, what was
/// answered, each on its part of one line. Opened, its list says the answers.
pub(super) fn answered_words<'a>(t: Tokens, a: &Answered, open: bool) -> El<'a> {
    let words = |said: String, ink: Color| fit(said, t.s(BODY)).line(t.s(BODY) * LOG_LINE).color(ink);
    let ink = if open { t.muted_foreground } else { t.foreground };
    container(crate::fit::pair(words(a.asked(), t.muted_foreground), words(a.given(), ink), 6.0)).padding(LOG_PAD).width(Length::Fill).into()
}

/// Each question with the answer under it (`QuestionAnswerHistory`).
pub(super) fn answered_list<'a>(t: Tokens, a: &'a Answered) -> El<'a> {
    let words = |said: &'a str| prose(t, said.trim()).size(t.s(BODY)).line_height(BODY_LINE).color(t.muted_foreground);
    let mut list = Column::new().spacing(8);
    for (question, answer) in &a.pairs {
        list = list.push(column![words(question), container(words(answer)).padding(Padding { left: 12.0, ..Padding::ZERO })].spacing(4));
    }
    container(list).padding(Padding { top: 8.0, bottom: 4.0, left: 30.0, right: 2.0 }).width(Length::Fill).into()
}

/// What a tool call was given and what came back (`buildToolCallExpandedBody`), in the code font
/// under its row: the call, unless the row says it already, then the first of the output.
pub(super) fn step_details<'a>(t: Tokens, given: &str, output: Option<&str>, said: &str) -> El<'a> {
    const LINES: usize = 40;
    let mono = |s: String, ink: Color| crate::select::plain::<Msg>(s, mark(t)).size(t.s(12.0)).line_height(LOG_LINE).font(uifont::code_font()).color(ink).wrapping(Wrapping::WordOrGlyph);
    let mut col = Column::new().spacing(8);
    let given = given.trim();
    if !given.is_empty() && given != said.trim() {
        col = col.push(mono(crate::timeline::given(given), fade(t.foreground, 0.85)));
    }
    col = col.push(match output.map(str::trim_end) {
        None => mono("No output yet.".to_owned(), t.muted_foreground),
        Some("") => mono("No output.".to_owned(), t.muted_foreground),
        Some(out) => {
            let more = out.lines().count().saturating_sub(LINES);
            let mut shown = clip_chars(&out.lines().take(LINES).collect::<Vec<_>>().join("\n"), 6000);
            if more > 0 {
                shown.push_str(&format!("\n… {more} more line{}", if more == 1 { "" } else { "s" }));
            }
            mono(shown, t.muted_foreground)
        }
    });
    // `WorkLogDetails`: under the label, 28 px in.
    container(col).padding(Padding { top: 2.0, bottom: 6.0, left: 30.0, right: 2.0 }).width(Length::Fill).into()
}

/// What a subagent does now, or its last words. Those are often Markdown: here they stand without
/// its marks, where the Electron app shows them as they were written.
pub(crate) fn sub_line(s: &Subagent) -> Option<String> {
    let line = polaris_core::subagent::detail(s)?;
    let line = if s.status == SubStatus::Running { line } else { crate::mdtable::plain(markdown::Content::parse(&line).items()) };
    (!line.is_empty()).then_some(line)
}

/// A subagent's mark (`SubagentAvatar`): the provider's logo in a round tile, with a ring of the
/// page's colour so that marks can overlap, and a dot for how the agent is doing.
pub(crate) fn sub_mark<'a>(t: Tokens, provider: ProviderKind, status: Option<SubStatus>) -> El<'a> {
    let logo = crate::icons::provider_logo(crate::pages::logo_id(provider), t.s(14.0), t);
    let tile = container(logo).center(t.s(20.0)).style(move |_| surface(t.muted, fade(t.border, 0.7), 99.0));
    let ringed = container(tile).padding(2).style(move |_| surface(t.background, Color::TRANSPARENT, 99.0));
    let Some(status) = status else { return ringed.into() };
    let ink = match status {
        SubStatus::Running => t.info,
        SubStatus::Completed => t.success,
        SubStatus::Failed => t.error,
        SubStatus::Stopped => fade(t.muted_foreground, 0.6),
    };
    let dot = container(container(space().width(t.s(6.0)).height(t.s(6.0))).style(move |_| surface(ink, Color::TRANSPARENT, 99.0))).padding(1).style(move |_| surface(t.background, Color::TRANSPARENT, 99.0));
    stack![ringed, container(dot).width(t.s(24.0)).height(t.s(24.0)).align_x(Alignment::End).align_y(Alignment::End)].into()
}

/// The chips of a message's attachments, or of the composer's with a remove button on each. A
/// click on a picture shows it large, with the others of the same message beside it.
pub(super) fn attachment_chips<'a>(t: Tokens, all: &'a [polaris_core::attachment::Attachment], composing: bool) -> impl Iterator<Item = El<'a>> {
    let shown = |a: &&polaris_core::attachment::Attachment| a.is_image() && a.path.is_file();
    let pictures: Vec<_> = all.iter().filter(shown).map(|a| crate::viewer::Picture { path: a.path.clone(), name: a.name.clone() }).collect();
    let mut nth = 0;
    all.iter().enumerate().map(move |(i, a)| {
        let open = shown(&a).then(|| {
            nth += 1;
            Msg::Viewer(crate::viewer::ViewerMsg::Open(pictures.clone(), nth - 1))
        });
        attachment_chip(t, a, composing.then_some(i), open)
    })
}

/// An attached file: a chip with its name and size (`FileChipContent`). With an index it has a
/// remove button (the composer), and with a message it is a picture, which `open` shows large.
pub(super) fn attachment_chip<'a>(t: Tokens, a: &'a polaris_core::attachment::Attachment, remove: Option<usize>, open: Option<Msg>) -> El<'a> {
    if let Some(open) = open {
        // The picture itself: large in the conversation, small while composing.
        let side = if remove.is_some() { 64.0 } else { 220.0 };
        let mut picture = iced::widget::image(iced::widget::image::Handle::from_path(&a.path)).border_radius(10.0);
        picture = if remove.is_some() { picture.width(side).height(side).content_fit(iced::ContentFit::Cover) } else { picture.width(iced::Length::Shrink).height(iced::Length::Fixed(side)).content_fit(iced::ContentFit::Contain) };
        let picture = iced::widget::mouse_area(picture).on_press(open).interaction(iced::mouse::Interaction::ZoomIn);
        let Some(i) = remove else { return picture.into() };
        let close = button(icon("x", t.s(11.0), Color::WHITE)).on_press(Msg::RemoveAttachment(i)).padding(3).flat(Some(Color::from_rgba(0.0, 0.0, 0.0, 0.6)), Color::BLACK, Color::WHITE, 99.0);
        return stack![picture, container(close).padding(3).align_right(side)].width(side).height(side).into();
    }
    let look = crate::citations::Chip::of(t, 0.136, 237.0);
    let name = container(fit(a.name.as_str(), t.s(12.0)).font(uifont::medium()).color(look.ink).line(t.s(15.0)).keep_end()).max_width(t.s(288.0));
    let mut all = row![crate::file_icons::file_icon(t, &a.name, t.s(14.0)), name].spacing(4).align_y(Alignment::Center);
    if a.bytes > 0 {
        all = all.push(text(polaris_core::attachment::size_words(a.bytes)).size(t.s(10.0)).color(look.ink).wrapping(Wrapping::None));
    }
    if let Some(i) = remove {
        all = all.push(look.act(t, "x", 11.0, Msg::RemoveAttachment(i), false));
    }
    look.around(all)
}

/// What the agent heard of its work in the background, where it went on by itself
/// (`Notification.ts` in the Electron app). It reads as a step does, and has nothing to open.
pub(super) fn woke_line<'a>(t: Tokens, m: &'a Message) -> El<'a> {
    use polaris_core::background::{self, Kind};
    let Message::Tool { summary, is_error, .. } = m else { return space().into() };
    let name = match background::kind(m) {
        _ if *is_error => "circle-alert",
        Kind::Subagent => "bot",
        Kind::Command => "terminal",
        Kind::Monitor => "eye",
        Kind::Other => "zap",
    };
    let line = log_line(t, icon(name, t.s(16.0), t.muted_foreground), log_words(t, summary.clone(), t.muted_foreground));
    container(line).padding([2, 2]).width(Length::Fill).into()
}

/// The icon for a tool call (terminal for commands, pencil for edits, ...).
pub fn tool_icon(name: &str) -> &'static str {
    crate::timeline::Action::of(name).icon()
}

/// Indexes of the thinking messages in the turn that holds `idx` (a turn runs from one prompt to
/// the next; a steer is part of its turn).
pub(super) fn turn_thoughts(msgs: &[Message], idx: usize) -> Vec<usize> {
    let is_user = Message::starts_turn;
    let lo = msgs[..idx].iter().rposition(is_user).map_or(0, |p| p + 1);
    let hi = msgs[idx..].iter().position(is_user).map_or(msgs.len(), |p| idx + p);
    (lo..hi).filter(|&k| matches!(msgs[k], Message::Thinking { .. })).collect()
}

/// Whether the user message at `idx` failed: its turn ended in an error before any answer.
pub(super) fn send_failed(msgs: &[Message], idx: usize) -> bool {
    let mut error = false;
    for m in msgs[idx + 1..].iter().take_while(|m| !matches!(m, Message::User { .. }) && !m.starts_turn()) {
        match m {
            Message::Assistant { .. } => return false,
            Message::Error { .. } => error = true,
            _ => {}
        }
    }
    error
}

impl App {
    /// The rows of a thread's timeline from the message at `start` on.
    pub(super) fn timeline_rows(&self, thread: &Thread, start: usize) -> Vec<crate::timeline::Row> {
        // A call that started a subagent is drawn as that agent, not as a step.
        let sub = |id: &str| thread.subagent(id).map(|s| s.status == SubStatus::Running);
        crate::timeline::rows_with(&thread.messages, start, self.running.contains_key(&thread.id), &|key| self.expanded.contains(&(thread.id.clone(), key)), &sub, &|id: &str| thread.plan(id).is_some())
    }

    /// Has the timeline show the message at `at`: the earlier ones as far back as the prompt of
    /// its turn, and the turn itself when it is folded over it.
    pub(crate) fn show_message(&mut self, id: &str, at: usize) {
        use crate::timeline::{Row as Line, TURN_KEY};
        let Some(thread) = self.thread(id) else { return };
        let turn = thread.messages[..at].iter().rposition(Message::starts_turn).unwrap_or(0);
        let start = self.shown_from(thread).min(turn);
        let (all, lines) = (thread.messages.len(), self.timeline_rows(thread, start));
        let there = lines.iter().any(|l| matches!(l, Line::Message { at: k, .. } if *k == at));
        let fold = lines.iter().rev().find_map(|l| if let Line::Fold { at: k, .. } = l { Some(*k).filter(|k| *k <= at) } else { None });
        if all - start > 60 {
            self.limits.insert(id.to_owned(), all - start);
        }
        if let Some(k) = fold.filter(|_| !there) {
            self.expanded.insert((id.to_owned(), TURN_KEY + k));
        }
    }

    /// The message list. `timeline::rows` says which rows it has; this draws them.
    pub(super) fn timeline<'a>(&'a self, t: Tokens, thread: &'a Thread, width: f32) -> Column<'a, Msg> {
        use crate::timeline::{Row as Line, TURN_KEY};
        let mut msgs = Column::new().width(Length::Fill);
        let start = self.shown_from(thread);
        let below = |el: El<'a>, px: f32| -> El<'a> { container(el).width(Length::Fill).padding(Padding { bottom: px, ..Padding::ZERO }).into() };
        if start > 0 {
            let more = ui::btn(format!("Show {} earlier messages", start.min(60))).ghost().small().on(Msg::ShowEarlier(thread.id.clone())).el(t);
            msgs = msgs.push(below(container(more).center_x(Length::Fill).into(), 16.0));
        }
        let toggle = |key: usize| Msg::ToggleWork(thread.id.clone(), key);
        let steps = |range: &std::ops::Range<usize>| self.work_list(t, thread, range.start, &thread.messages[range.clone()]);
        let lines = self.timeline_rows(thread, start);
        // Where the conversation was forked, or came from: a divider ahead of the turn after.
        // One above the messages in sight waits until they are shown.
        let marks = crate::timeline::fork_marks(thread, &self.store.state.threads);
        let mut marks = marks.iter().filter(|(at, _)| *at >= start).map(|(at, mark)| (crate::timeline::slot(&lines, *at), mark)).peekable();
        for (k, line) in lines.iter().enumerate() {
            while let Some((_, mark)) = marks.next_if(|(slot, _)| *slot <= k) {
                msgs = msgs.push(self.mark_divider(t, thread, mark));
            }
            // A reply of which nothing shows yet (`streamed.rs`) is not there: "Thinking" stands
            // for it, as before its first word came.
            if let Line::Message { at, .. } = line
                && let Message::Assistant { text, .. } = &thread.messages[*at]
                && self.streams.unseen(&thread.id, *at, text)
            {
                continue;
            }
            // Work rows that follow one another are one list (`WorkLogBlock`): no gap between
            // them, 8 px under the last, 4 px under an opened list.
            let (gap, listed) = if lines.get(k + 1).is_some_and(Line::is_work) { (0.0, 0.0) } else { (8.0, 4.0) };
            msgs = msgs.push(match line {
                Line::Fold { at, secs, open } => below(self.turn_fold(t, format!("Worked for {}", duration(*secs)), *open, toggle(TURN_KEY + at)), 6.0),
                Line::Working => below(self.working_head(t, thread), 6.0),
                Line::Message { at, settled } => {
                    let el = self.message(t, thread, *at, width, !settled);
                    // It comes in once: a row above it that goes (the turn's head, when the
                    // turn is over) does not bring it in again.
                    let arrives = crate::anim::reveal(el, t.background, 14.0).rise(10.0).duration(0.26).id(key_of(&("message", &thread.id, *at)));
                    // An answer the turn goes on from sits closer to the work that follows it.
                    let row = below(arrives.into(), if *settled { 16.0 } else { 8.0 });
                    if matches!(thread.messages[*at], Message::User { .. }) { crate::minimap::mark(row, key_of(&thread.id), *at) } else { row }
                }
                Line::Thought { at } => below(self.thought(t, thread, *at, true), gap),
                Line::Step { at } => below(self.step_row(t, thread, *at, true), gap),
                Line::Plan { at } => below(self.plan_card(t, thread, *at, width), 16.0),
                Line::Stopped { early, .. } => below(stopped_divider(t, *early), 8.0),
                Line::Compaction { at, active } => below(self.compaction_line(t, &thread.messages[*at], *active), 16.0),
                Line::Woke { at } => below(woke_line(t, &thread.messages[*at]), 8.0),
                Line::Group { range, open } => {
                    let head = self.work_summary(t, &thread.messages[range.clone()], toggle(range.start));
                    if *open { below(column![head, crate::anim::grow(steps(range))].into(), listed) } else { below(head, gap) }
                }
                Line::Subagents { range, open } => below(self.subagent_rows(t, thread, range, *open, toggle(crate::timeline::SUB_KEY + range.start)), if *open { listed } else { gap }),
                Line::Live { range, show, open } => {
                    let head = self.work_live(t, thread, *show, toggle(range.start));
                    if *open { below(column![head, steps(range)].into(), listed) } else { below(head, gap) }
                }
                Line::Thinking { range, open } => {
                    let head = self.thinking_row(t, thread, range.as_ref().map(|r| toggle(r.start)));
                    match range.as_ref().filter(|_| *open) {
                        Some(r) => below(column![head, steps(r)].into(), listed),
                        None => below(head, gap),
                    }
                }
            });
        }
        for (_, mark) in marks {
            msgs = msgs.push(self.mark_divider(t, thread, mark));
        }
        msgs
    }

    /// The divider for a fork: in the copy, where it left its source; in the source, where a copy
    /// was taken, and where what was said in one was handed back (`V2LifecycleRow.tsx`). A click
    /// opens the other conversation.
    pub(super) fn mark_divider<'a>(&'a self, t: Tokens, thread: &'a Thread, mark: &crate::timeline::ForkMark) -> El<'a> {
        use crate::timeline::ForkMark;
        let (label, hint, other) = match mark {
            ForkMark::From(source) => ("Forked from conversation", "Open source conversation", source.clone()),
            ForkMark::To(fork) => ("Conversation fork", "Open fork", Some(fork.clone())),
            ForkMark::Handoff(k) => {
                let Some(h) = thread.handoffs.get(*k) else { return space().into() };
                let end = |who: &polaris_core::lineage::Who| -> El<'a> {
                    let model = self.settings().model_label(who.provider, who.model.as_deref());
                    let hint = format!("{} · {model}", who.provider.label());
                    let logo = crate::icons::provider_logo(crate::pages::logo_id(who.provider), t.s(12.0), t);
                    let name = small(t, model, fade(agent_ink(t, who.provider), 0.7)).font(uifont::medium());
                    ui::tip(t, row![logo, name].spacing(4).align_y(Alignment::Center), hint, None, Position::Top)
                };
                let ends = row![end(&h.by), icon("arrow-right", t.s(12.0), fade(t.muted_foreground, 0.7)), end(&h.to)].spacing(6).align_y(Alignment::Center);
                return divider(t, "arrow-right-left", t.muted_foreground, "Context handoff", Some(ends.into()), "", None);
            }
        };
        divider(t, "git-fork", t.muted_foreground, label, None, hint, other.map(Msg::SelectThread))
    }

    /// A plan the agent proposed (`ProposedPlanCard.tsx`): its title, the menu of what can be
    /// done with it, and its words. A long one shows its first lines until it is unfolded.
    pub(super) fn plan_card<'a>(&'a self, t: Tokens, thread: &'a Thread, at: usize, width: f32) -> El<'a> {
        use polaris_core::plan;
        let Some(Message::Tool { id, .. }) = thread.messages.get(at) else { return space().into() };
        let Some(k) = thread.plans.iter().position(|p| p.id == *id) else { return space().into() };
        let p = &thread.plans[k];
        let md = self.plan_md.get(&thread.id).and_then(|all| all.get(k));
        let key = crate::timeline::PLAN_KEY + at;
        let (folds, open) = (plan::folds(&p.markdown), self.expanded.contains(&(thread.id.clone(), key)));
        let badge = container(text("Plan").size(t.s(12.0)).font(uifont::medium()).color(t.foreground).wrapping(Wrapping::None))
            .center_y(t.s(18.0))
            .padding([0, 4])
            .style(move |_| surface(t.muted, Color::TRANSPARENT, 4.0));
        let title = fit(plan::title(&p.markdown).unwrap_or_else(|| "Proposed plan".to_owned()), t.s(14.0)).font(uifont::medium()).color(t.foreground).width(Length::Fill);
        let more = ui::btn("").icon("ellipsis").small().on(Msg::Plan(PlanMsg::Menu(thread.id.clone(), p.id.clone()))).el(t);
        let head = row![row![badge, title].spacing(8).align_y(Alignment::Center).width(Length::Fill), more].spacing(12).align_y(Alignment::Center);
        // Inside the row's 4 px, the card's line and its 20 px.
        let room = width - 8.0 - 2.0 - 40.0;
        let draw = |r: &'a Reply| -> El<'a> { markdown::view_with(r.content.items(), md_settings(t), &CopyViewer::new(t, self.copied.as_deref()).card(&self.blocks, r, room).within(self.thread_dir(&thread.id))) };
        let words: El<'a> = match md {
            Some(m) => draw(m.preview.as_ref().filter(|_| !open).unwrap_or(&m.full)),
            None => prose(t, plan::displayed(&p.markdown)).size(t.s(BODY)).line_height(BODY_LINE).color(fade(t.foreground, 0.8)).into(),
        };
        let mut all = column![head].width(Length::Fill);
        if folds && !open {
            // The first lines, cut at 416 px, going over into the card at their end.
            let veil = iced::gradient::Linear::new(std::f32::consts::PI).add_stop(0.0, Color { a: 0.0, ..t.card }).add_stop(0.5, fade(t.card, 0.8)).add_stop(1.0, fade(t.card, 0.95));
            let dusk = container(space()).width(Length::Fill).height(t.s(96.0)).style(move |_| container::Style { background: Some(Background::Gradient(veil.into())), ..Default::default() });
            let cut = container(words).width(Length::Fill).max_height(t.s(416.0)).clip(true);
            all = all.push(container(stack![cut, container(dusk).width(Length::Fill).height(Length::Fill).align_y(Alignment::End)]).padding(Padding { top: 16.0, ..Padding::ZERO }));
        } else {
            all = all.push(container(words).width(Length::Fill).padding(Padding { top: 16.0, ..Padding::ZERO }));
        }
        if folds {
            let toggle = ui::btn(if open { "Collapse plan" } else { "Expand plan" }).on(Msg::ToggleWork(thread.id.clone(), key)).el(t);
            all = all.push(container(toggle).center_x(Length::Fill).padding(Padding { top: 16.0, ..Padding::ZERO }));
        }
        let (bg, edge) = (Color { a: 0.7 * t.card.a, ..t.card }, fade(t.border, 0.8));
        container(container(all).padding(20).width(Length::Fill).style(move |_| surface(bg, edge, 24.0))).padding([2, 4]).width(Length::Fill).into()
    }

    /// What can be done with a plan, under its card's "…" button: the menu ends where the
    /// button ends.
    pub fn plan_menu_overlay<'a>(&'a self, t: Tokens, menu: &'a PlanMenu) -> El<'a> {
        use polaris_core::plan;
        let words = self.thread(&menu.thread_id).and_then(|th| th.plan(&menu.plan_id)).map(|p| plan::export(&p.markdown));
        // Just copied: the row says so, as the web's does.
        let copied = words.is_some() && self.copied == words;
        let local = self.thread_dir(&menu.thread_id).is_some();
        let rows = [
            ui::item(if copied { "Copied!" } else { "Copy to clipboard" }).on(Msg::Plan(PlanMsg::Copy)).el(t),
            ui::item("Download as markdown").on(Msg::Plan(PlanMsg::Download)).el(t),
            ui::item("Save to workspace").on(local.then_some(Msg::Plan(PlanMsg::SaveOpen))).el(t),
        ];
        let (w, h) = (184.0, 3.0 * ui::CONTROL + 10.0);
        let at = iced::Point::new(menu.at.x - t.s(w) + 12.0, menu.at.y + 16.0);
        ui::floating(t, self.window, ui::menu(t, w, rows), at, iced::Size::new(t.s(w), t.s(h)), Msg::Plan(PlanMsg::CloseMenu))
    }

    /// The dialog that saves a plan into the thread's folder ("Save plan to workspace").
    pub fn plan_save_overlay<'a>(&'a self, t: Tokens, save: &'a PlanSave) -> El<'a> {
        use polaris_core::plan;
        let root = self.thread_dir(&save.thread_id).map_or_else(|| "the workspace".to_owned(), |d| d.display().to_string());
        let name = self.thread(&save.thread_id).and_then(|th| th.plan(&save.plan_id)).map_or_else(|| "plan.md".to_owned(), |p| plan::file_name(&p.markdown));
        let close = (!save.busy).then_some(Msg::Plan(PlanMsg::SaveClose));
        let title = text("Save plan to workspace").size(t.s(20.0)).line_height(1.0).font(uifont::semibold()).color(t.foreground);
        let note = iced::widget::rich_text::<(), Msg, iced::Theme, iced::Renderer>([
            iced::widget::span("Enter a path relative to ").font(uifont::current()),
            iced::widget::span(root).font(uifont::code_font()),
            iced::widget::span(".").font(uifont::current()),
        ])
        .size(t.s(14.0))
        .color(t.muted_foreground)
        .wrapping(Wrapping::WordOrGlyph)
        .width(Length::Fill);
        let head = container(column![title, note].spacing(8)).padding(Padding { top: 24.0, left: 24.0, right: 24.0, bottom: 12.0 }).width(Length::Fill);
        let label = text("Workspace path").size(t.s(12.0)).font(uifont::medium()).color(t.foreground);
        let field = crate::fields::input(&name, &save.path, |s| Msg::Plan(PlanMsg::SavePath(s)), |i| {
            i.id(PLAN_PATH_ID).font(uifont::current()).size(t.s(14.0)).padding([7, 11]).on_submit(Msg::Plan(PlanMsg::Save)).style(move |_, s| ui::field_style(t, s))
        });
        let mut panel = column![label, field].spacing(6);
        if let Some(e) = &save.error {
            panel = panel.push(text(e.as_str()).size(t.s(12.0)).color(t.error_text));
        }
        let panel = container(panel).padding(Padding { top: 4.0, left: 24.0, right: 24.0, bottom: 24.0 }).width(Length::Fill);
        let buttons = row![
            ui::btn("Cancel").on_maybe(close.clone()).el(t),
            ui::btn(if save.busy { "Saving..." } else { "Save" }).primary().on_maybe((!save.busy).then_some(Msg::Plan(PlanMsg::Save))).el(t),
        ]
        .spacing(8);
        // The foot stands on a tint that ends in the dialog's own corners.
        let tint = Color { a: 0.72 * t.muted.a, ..t.muted };
        let foot = container(row![space::horizontal(), buttons]).padding([16, 24]).width(Length::Fill).style(move |_| container::Style {
            background: Some(Background::Color(tint)),
            border: Border { radius: iced::border::Radius { top_left: 0.0, top_right: 0.0, bottom_right: ui::DIALOG_RADIUS - 1.0, bottom_left: ui::DIALOG_RADIUS - 1.0 }, ..Default::default() },
            ..Default::default()
        });
        let x = button(icon("x", t.s(16.0), t.muted_foreground)).on_press_maybe(close.clone()).padding(6).flat(None, t.accent, t.muted_foreground, 8.0);
        let sheet = column![head, panel, ui::line(t), foot].width(Length::Fill);
        let width = t.s(576.0).min(self.window.width - 32.0).max(280.0);
        let card = container(stack![sheet, container(x).width(Length::Fill).align_x(Alignment::End).padding(8)]).padding(1).width(width).style(ui::dialog_style(t));
        // A click beside the dialog closes it, unless the plan is being written.
        let backdrop = ui::behind(close.unwrap_or(Msg::Nothing));
        stack![backdrop, container(crate::anim::reveal(solid(card), t.card, ui::DIALOG_RADIUS).pop()).center(Length::Fill)].into()
    }

    /// The agents a turn started for parts of its work (`V2SubagentGroup`): their marks, how
    /// many they are, how they are doing and for how long. A click lists them, each with what
    /// it is doing or said last (`V2LifecycleRow`), and a click on one opens what it did in
    /// the panel at the right.
    pub(super) fn subagent_rows<'a>(&'a self, t: Tokens, thread: &'a Thread, range: &std::ops::Range<usize>, open: bool, toggle: Msg) -> El<'a> {
        use polaris_core::subagent::{self, Tone};
        let group: Vec<&'a Subagent> = thread.messages[range.clone()].iter().filter_map(|m| if let Message::Tool { id, .. } = m { thread.subagent(id) } else { None }).collect();
        let (label, status, tone) = subagent::summary(&group);
        let now = now_secs();
        let ink = if open || tone == Tone::Working { t.foreground } else { fade(t.muted_foreground, 0.8) };
        let status_ink = match tone {
            Tone::Working => t.info_text,
            Tone::Failed => t.error_text,
            _ => t.muted_foreground,
        };
        // The marks overlap, three at most, then how many more there are (`-space-x-1.5`).
        // A stack is as wide as its first layer: that one is the room all of them take.
        let step = t.s(18.0);
        let shown = group.len().clamp(1, 4);
        let mut marks = iced::widget::Stack::new().push(space().width(step * (shown - 1) as f32 + t.s(24.0)).height(t.s(24.0)));
        for (k, s) in group.iter().take(3).enumerate() {
            marks = marks.push(container(sub_mark(t, thread.provider, (group.len() == 1).then_some(s.status))).padding(Padding { left: step * k as f32, ..Padding::ZERO }));
        }
        if group.len() > 3 {
            let more = container(text(format!("+{}", group.len() - 3)).size(t.s(10.0)).font(uifont::medium()).color(t.muted_foreground)).center(t.s(24.0)).style(move |_| surface(t.muted, t.background, 99.0));
            marks = marks.push(container(more).padding(Padding { left: step * 3.0, ..Padding::ZERO }));
        }
        let began = group.iter().map(|s| s.started_at).min().unwrap_or(now);
        let ended = if tone == Tone::Working { now } else { group.iter().filter_map(|s| s.ended_at).max().unwrap_or(began) };
        let words = column![text(label).size(t.s(12.0)).font(uifont::semibold()).color(ink), text(status).size(t.s(10.0)).color(status_ink)].width(Length::Fill);
        let time = text(duration(ended.saturating_sub(began))).size(t.s(10.0)).font(uifont::code_font()).color(t.muted_foreground);
        let fold = icon(if open { "chevron-up" } else { "chevron-down" }, t.s(14.0), t.muted_foreground);
        let head = quiet(container(row![marks, words, time, fold].spacing(12).align_y(Alignment::Center)).padding([8, 4]).width(Length::Fill), toggle, Color::TRANSPARENT, 6.0);
        if !open {
            return head.into();
        }
        let mut list = Column::new();
        for s in &group {
            let detail = sub_line(s);
            let state = subagent::status_label(s.status);
            let failed = s.status == SubStatus::Failed;
            let quiet_ink = if failed { t.error_text } else { t.muted_foreground };
            let mut title = row![fit(s.title.as_str(), t.s(12.0)).font(uifont::medium()).color(t.foreground)].spacing(8).align_y(Alignment::Center);
            // With a line of its own to show, the status moves up beside the title.
            if detail.is_some() && s.status != SubStatus::Completed {
                title = title.push(text(state).size(t.s(10.0)).color(quiet_ink).wrapping(Wrapping::None));
            }
            let under = fit(detail.unwrap_or_else(|| state.to_owned()), t.s(11.0)).color(quiet_ink).width(Length::Fill);
            let spent = s.ended_at.unwrap_or(now).saturating_sub(s.started_at);
            let line = row![
                sub_mark(t, thread.provider, Some(s.status)),
                column![title, under].width(Length::Fill),
                text(duration(spent)).size(t.s(10.0)).font(uifont::code_font()).color(fade(t.muted_foreground, 0.8)),
                icon("chevron-right", t.s(14.0), fade(t.muted_foreground, 0.6)),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            list = list.push(quiet(container(line).padding([6, 8]).width(Length::Fill), Msg::OpenSubagent(thread.id.clone(), s.id.clone()), fade(t.accent, 0.2), 6.0));
        }
        let card_bg = Color { a: t.card.a * 0.3, ..t.card };
        let card = container(list).padding(4).width(Length::Fill).style(move |_| surface(card_bg, fade(t.border, 0.6), 8.0));
        column![head, container(card).padding(Padding { top: 4.0, bottom: 4.0, ..Padding::ZERO })].into()
    }

    /// "Worked for 42s" with a chevron, over a hairline (`TurnFoldTimelineRow`): a click opens
    /// the turn. The words light up under the pointer.
    pub(super) fn turn_fold<'a>(&self, t: Tokens, label: String, open: bool, toggle: Msg) -> El<'a> {
        let words = |ink: Color| -> El<'a> {
            let mark = icon(if open { "chevron-down" } else { "chevron-right" }, t.s(14.0), ink);
            container(row![text(label.clone()).size(t.s(BODY)).line_height(LOG_LINE).color(ink), mark].spacing(4).align_y(Alignment::Center)).padding([0, 4]).into()
        };
        let face = quiet(iced::widget::hover(words(t.muted_foreground), words(t.foreground)), toggle, Color::TRANSPARENT, 6.0);
        column![container(face).padding(Padding { top: 4.0, bottom: 8.0, ..Padding::ZERO }), hairline(fade(t.border, 0.6))].into()
    }

    /// The activity orb for what `thread` is doing (`ActivityOrb.tsx`), 20 px, in the first
    /// colour of its reasoning level's beam, or the theme's own where the level has none.
    pub(super) fn activity_orb<'a>(&self, t: Tokens, thread: &Thread, thinking: bool) -> El<'a> {
        let (look, _) = self.thread_orb(thread, thinking);
        let ink = match fx::tier_for(Some(thread.level())) {
            fx::Tier::None | fx::Tier::Neutral => None,
            tier => fx::ink(tier, t.dark),
        };
        crate::still::still(Orb { look, color: ink.unwrap_or(t.primary), speed: 1.0 }).width(t.s(20.0)).height(t.s(20.0)).into()
    }

    /// The running turn's head (`WorkingTimelineRow`), under its prompt: the orb for what the
    /// agent is doing, then how long it has been at it, over a hairline. In calm mode the words
    /// stand alone.
    pub(super) fn working_head<'a>(&self, t: Tokens, thread: &Thread) -> El<'a> {
        let words = match self.started.get(&thread.id) {
            Some(at) => format!("Working for {}", duration(at.elapsed().as_secs())),
            None => "Working...".to_owned(),
        };
        let label = text(words).size(t.s(BODY)).line_height(LOG_LINE).color(t.muted_foreground);
        let line: El<'a> = if self.settings().calm {
            container(label).center_y(t.s(24.0)).padding([0, 4]).into()
        } else {
            // The orb has the icon slot of the rows under it, so "Working" and "Thinking" start in one column.
            row![container(self.activity_orb(t, thread, false)).center(t.s(24.0)), label].spacing(6).align_y(Alignment::Center).height(t.s(24.0)).padding([0, 2]).into()
        };
        column![container(line).padding(Padding { top: 4.0, bottom: 8.0, ..Padding::ZERO }), hairline(fade(t.border, 0.6))].into()
    }

    /// "Ran 5 commands and read 1 file": a group of steps on one line that a click lists
    /// (`WorkGroupHeader`).
    pub(super) fn work_summary<'a>(&'a self, t: Tokens, items: &'a [Message], toggle: Msg) -> El<'a> {
        let (name, label) = crate::timeline::summary(items);
        let line = log_line(t, icon(name, t.s(16.0), t.muted_foreground), log_words(t, label, t.muted_foreground));
        quiet(container(line).padding([2, 2]).width(Length::Fill), toggle, Color::TRANSPARENT, 6.0).into()
    }

    /// The running turn's line for its latest steps (`LiveWorkEntryTimelineRow`): what the one it
    /// shows does, with a band of light crossing the words. A click lists the steps.
    pub(super) fn work_live<'a>(&'a self, t: Tokens, thread: &'a Thread, at: usize, toggle: Msg) -> El<'a> {
        let m = &thread.messages[at];
        if let Some(a) = answers_to(thread, m) {
            let line = log_line(t, icon(crate::timeline::Action::Ask.icon(), t.s(16.0), t.muted_foreground), answered_words(t, a, false));
            return quiet(container(line).padding([2, 2]).width(Length::Fill), toggle, Color::TRANSPARENT, 6.0).into();
        }
        let name = match m {
            Message::Tool { name, .. } => crate::timeline::Action::of(name).icon(),
            _ => "brain",
        };
        let words = match m {
            Message::Tool { id, .. } if thread.plans.iter().any(|p| p.unfinished && p.id == *id) => "Writing a plan".to_owned(),
            _ => clip_chars(&crate::timeline::live_label(m, self.workplace(thread)), 600),
        };
        let label = crate::anim::sweep(log_text(t, words), Band::Shine, t.muted_foreground, t.foreground).still(self.stands_still());
        let line = log_line(t, icon(name, t.s(16.0), t.muted_foreground), container(label).padding(LOG_PAD));
        quiet(container(line).padding([2, 2]).width(Length::Fill), toggle, Color::TRANSPARENT, 6.0).into()
    }

    /// Where the agent summed the talk up to make room for more (`ContextCompactionTimelineRow`):
    /// a line across the timeline, its words crossed by a band of light while it is at it.
    pub(super) fn compaction_line<'a>(&'a self, t: Tokens, m: &'a Message, active: bool) -> El<'a> {
        let ink = t.muted_foreground;
        let words = text(polaris_core::compaction::label(m, active)).size(t.s(12.0)).line_height(4.0 / 3.0).wrapping(Wrapping::None);
        let words: El<'a> = if active {
            crate::anim::sweep(words, Band::Shine, ink, t.foreground).within(t.s(12.0) + 6.0, 0.0).still(self.stands_still()).into()
        } else {
            words.color(ink).into()
        };
        let line = fade(t.border, 0.7);
        let middle = row![icon("minimize-2", t.s(12.0), ink), words].spacing(6).align_y(Alignment::Center);
        container(row![ui::rule_of(line), middle, ui::rule_of(line)].spacing(12).align_y(Alignment::Center)).padding([4, 0]).width(Length::Fill).into()
    }

    /// "Thinking", the last row of a running turn with no step to show (`ThinkingTimelineRow`):
    /// the orb (a brain in calm mode) and the word, with a band of light crossing the row. With
    /// `toggle` it stands for steps, which a click lists.
    pub(super) fn thinking_row<'a>(&'a self, t: Tokens, thread: &'a Thread, toggle: Option<Msg>) -> El<'a> {
        let calm = self.settings().calm;
        let lead: El<'a> = if calm { icon("brain", t.s(16.0), t.muted_foreground).into() } else { self.activity_orb(t, thread, true) };
        // The band crosses the whole row: its 2 px at either side, the icon's slot and the gap.
        let word = crate::anim::sweep(log_text(t, "Thinking"), Band::Focus, t.muted_foreground, t.foreground).within(t.s(24.0) + 8.0, 2.0).still(calm);
        let face = container(log_line(t, lead, container(word).padding(LOG_PAD))).padding([2, 2]);
        match toggle {
            Some(msg) => quiet(face.width(Length::Fill), msg, Color::TRANSPARENT, 6.0).into(),
            None => face.into(),
        }
    }

    /// One tool call (`WorkEntryLogRow`): its icon and its words. A click opens what it was given
    /// and what came back. `alone`: it is a row of the timeline, not of an opened list.
    pub(super) fn step_row<'a>(&'a self, t: Tokens, thread: &'a Thread, idx: usize, alone: bool) -> El<'a> {
        let m = &thread.messages[idx];
        let Message::Tool { name, summary, output, is_error, .. } = m else { return space().into() };
        let open = self.expanded.contains(&(thread.id.clone(), TOOL_KEY + idx));
        if let Some(a) = answers_to(thread, m) {
            let line = log_line(t, icon(crate::timeline::Action::Ask.icon(), t.s(16.0), t.muted_foreground), answered_words(t, a, open)).push(chevron(t, open));
            let head: El<'a> = quiet(container(line).padding([if alone { 2 } else { 0 }, 2]).width(Length::Fill), Msg::ToggleWork(thread.id.clone(), TOOL_KEY + idx), Color::TRANSPARENT, 6.0).into();
            return if open { column![head, answered_list(t, a)].into() } else { head };
        }
        // A failed call keeps its place and its words; its icon says so, faintly.
        let ink = if *is_error { fade(t.error, 0.4) } else { t.muted_foreground };
        let folder = self.workplace(thread);
        let said = if alone { crate::timeline::lone_label(m, folder) } else { crate::timeline::label(name, summary, folder) };
        let words = clip_chars(&said, 600);
        // Still out, in the turn that runs: the light crosses its words.
        let out = output.is_none() && self.running.contains_key(&thread.id) && !thread.messages[idx..].iter().any(Message::starts_turn);
        let label: El<'a> = if out && !self.settings().calm {
            container(container(crate::anim::sweep(log_text(t, words), Band::Shine, t.muted_foreground, t.foreground)).padding(LOG_PAD)).width(Length::Fill).into()
        } else {
            log_words(t, words, t.muted_foreground)
        };
        let line = log_line(t, icon(crate::timeline::Action::of(name).icon(), t.s(16.0), ink), label).push(chevron(t, open));
        let head: El<'a> = quiet(container(line).padding([if alone { 2 } else { 0 }, 2]).width(Length::Fill), Msg::ToggleWork(thread.id.clone(), TOOL_KEY + idx), Color::TRANSPARENT, 6.0).into();
        if !open {
            return head;
        }
        column![head, step_details(t, summary, output.as_deref(), &said)].into()
    }

    /// Every step of a group, on the header's own lines (`WorkLogList`).
    pub(super) fn work_list<'a>(&'a self, t: Tokens, thread: &'a Thread, start: usize, items: &'a [Message]) -> El<'a> {
        let mut list = Column::new();
        for (k, m) in items.iter().enumerate() {
            let el: El<'a> = match m {
                // Only the turn's latest thought shows; the older ones open under it.
                Message::Thinking { .. } => {
                    if turn_thoughts(&thread.messages, start + k).last() != Some(&(start + k)) {
                        continue;
                    }
                    self.thought(t, thread, start + k, false)
                }
                Message::Tool { .. } => self.step_row(t, thread, start + k, false),
                _ => self.message(t, thread, start + k, LANE, false),
            };
            list = list.push(crate::anim::reveal(el, t.background, 6.0).rise(4.0));
        }
        list.into()
    }

    /// The thought at `idx`, folded to one line; a click opens its full text and the turn's older
    /// thoughts (the web's reasoning entry). `alone`: it is a row of the timeline, not of an opened
    /// list.
    pub(super) fn thought<'a>(&'a self, t: Tokens, thread: &'a Thread, idx: usize, alone: bool) -> El<'a> {
        let words = |k: usize| if let Message::Thinking { text } = &thread.messages[k] { text.as_str() } else { "" };
        let older: Vec<usize> = turn_thoughts(&thread.messages, idx).into_iter().filter(|k| *k < idx).collect();
        let open = self.expanded.contains(&(thread.id.clone(), THINK_KEY + idx));
        let label = if open { "Thought".to_owned() } else { clip_chars(&crate::timeline::thought_label(words(idx), "Thought"), 240) };
        let mut line = log_line(t, icon("brain", t.s(16.0), t.muted_foreground), log_words(t, label, t.muted_foreground));
        if !older.is_empty() && !open {
            line = line.push(container(text(format!("+{}", older.len())).size(t.s(12.0)).color(fade(t.muted_foreground, 0.7))).center_y(t.s(24.0)));
        }
        line = line.push(chevron(t, open));
        let head: El<'a> = quiet(container(line).padding([if alone { 2 } else { 0 }, 2]).width(Length::Fill), Msg::ToggleWork(thread.id.clone(), THINK_KEY + idx), Color::TRANSPARENT, 6.0).into();
        if !open {
            return head;
        }
        let read = self.md.get(&thread.id);
        let whole = |k: usize, ink: Color| -> El<'a> {
            match read.and_then(|all| all.get(k)?.as_ref()) {
                Some(md) => {
                    let body = markdown::view_with(md.content.items(), md_settings(t), &CopyViewer::new(t, self.copied.as_deref()));
                    container(body).style(move |_| container::Style { text_color: Some(ink), ..Default::default() }).into()
                }
                None => prose(t, words(k).trim()).size(t.s(BODY)).line_height(BODY_LINE).color(ink).into(),
            }
        };
        // `WorkLogDetails`: under the label, 28 px in.
        let mut col = Column::new().spacing(12).padding(Padding { top: 4.0, bottom: 4.0, left: 30.0, right: 2.0 });
        for k in older {
            col = col.push(whole(k, fade(t.muted_foreground, 0.75))).push(hairline(t.border));
        }
        column![head, col.push(whole(idx, t.muted_foreground))].into()
    }

    /// A row of the timeline is opened. If it is a thought, its Markdown is read now, and that of
    /// the ones it lists: most of them are never looked at.
    pub fn read_thoughts(&mut self, thread_id: &str, key: usize) {
        if !(THINK_KEY..crate::panel::STEP_KEY).contains(&key) {
            return;
        }
        let Some(thread) = self.store.state.threads.iter().find(|t| t.id == thread_id) else { return };
        let Some(read) = self.md.get_mut(thread_id).filter(|_| key - THINK_KEY < thread.messages.len()) else { return };
        for k in turn_thoughts(&thread.messages, key - THINK_KEY) {
            if let (Message::Thinking { text }, Some(md)) = (&thread.messages[k], read.get_mut(k)) {
                md.get_or_insert_with(|| Reply::parse(text));
            }
        }
    }

    /// `streaming`: the message is still arriving, so it has no footer yet.
    pub(super) fn message<'a>(&'a self, t: Tokens, thread: &'a Thread, idx: usize, width: f32, streaming: bool) -> El<'a> {
        let thread_id = thread.id.as_str();
        match &thread.messages[idx] {
            Message::Changes { .. } => self.changed_files(t, thread, idx, width),
            Message::User { text: s, attachments, at, steer } => {
                let failed = !s.is_empty() && send_failed(&thread.messages, idx);
                // The replies it quotes are chips over its words (`AssistantCitationChip.tsx`).
                let (quotes, words) = polaris_core::context::split_quotes(s);
                let mut col = column![].spacing(8).align_x(if quotes.is_empty() { Alignment::End } else { Alignment::Start });
                if !quotes.is_empty() {
                    col = col.push(row(quotes.iter().map(|q| crate::citations::chip(t, q, Place::Sent(thread_id, idx)))).spacing(6).wrap());
                }
                if !words.is_empty() {
                    col = col.push(prose(t, words).size(t.s(BODY)).line_height(BODY_LINE).color(t.foreground).source(Some(crate::said::PROMPT | idx as u64)));
                }
                if !attachments.is_empty() {
                    col = col.push(row(attachment_chips(t, attachments, false)).spacing(6).wrap());
                }
                let bubble = container(col).padding(12).max_width((width * 0.8).max(200.0)).style(move |_| surface(t.bubble, Color::TRANSPARENT, 18.0));
                let bubble = crate::winter::frost(bubble, 18.0).snow(8.0).key(crate::view::key_of(&(thread_id, idx)));
                let bubble: El<'a> = row![space::horizontal(), bubble].into();
                // One that steered the running turn says so above it (`UserMessageIntentMarker`).
                let bubble: El<'a> = if *steer { column![steer_mark(t), bubble].spacing(4).into() } else { bubble };
                if s.is_empty() {
                    return bubble;
                }
                // Under the bubble, at its right: when it was sent, then Copy (`MessagesTimeline`).
                // A prompt that got no answer says so there, to send it again.
                let mut actions = Row::new().spacing(8).align_y(Alignment::Center).padding(Padding { right: 4.0, ..Padding::ZERO });
                if failed {
                    actions = actions.push(text("Not sent").size(t.s(12.0)).color(t.error_text));
                }
                if let Some(at) = at {
                    actions = actions.push(time_of(t, *at, self.utc_offset));
                }
                // "Edit from here" stands next to Copy (`RevertUserMessageButton`) under a prompt
                // that began a turn, in the thread on screen.
                let copy = copy_mini(t, s, self.copied.as_deref(), "Copy message");
                if !*steer && self.sight().iter().any(|id| id == thread_id) {
                    actions = actions.push(row![edit_mini(t, thread_id, idx, !self.running.contains_key(thread_id)), copy].spacing(2));
                } else {
                    actions = actions.push(copy);
                }
                if failed {
                    // Kept in sight: there is nothing else to say what went wrong.
                    return column![bubble, container(actions).width(Length::Fill).align_x(Alignment::End)].spacing(4).into();
                }
                with_actions(bubble, actions.into(), 4.0, true)
            }
            Message::Assistant { text: s, at } => {
                let md = self.md.get(thread_id).and_then(|c| c.get(idx)).and_then(|c| c.as_ref());
                let body: El<'a> = match md {
                    Some(r) => {
                        let viewer = CopyViewer::new(t, self.copied.as_deref()).reply(&self.blocks, r, width - 8.0, idx).within(self.thread_dir(thread_id)).writing(streaming).runs(self.thread(thread_id).is_some_and(|th| self.term_takes(th)));
                        let settings = md_settings(t);
                        // A block that lands while the reply is written fades in
                        // (`.chat-markdown[data-streaming] > *`), unless motion is not wanted. One
                        // that was there is whole: opening a thread plays nothing.
                        let still = self.stands_still() || !self.streams.fresh(thread_id, idx);
                        let blocks = r.content.items().iter().enumerate().map(|(i, item)| {
                            let block = crate::anim::reveal(markdown::item(&viewer, settings, item, i), t.background, 0.0).rise(0.0).duration(crate::streamed::FADE).curve(crate::anim::ease_out_css);
                            block.still(still).id(key_of(&("block", thread_id, idx, i))).into()
                        });
                        column(blocks).spacing(settings.spacing).into()
                    }
                    None => prose(t, s.as_str()).size(t.s(BODY)).line_height(BODY_LINE).color(fade(t.foreground, 0.8)).source(Some(idx as u64)).into(),
                };
                let bot = match self.project(&thread.project_id) {
                    Some(p) => tinted_bot(t, &p.name, t.s(19.0), Mood::Idle, false, None),
                    None => orbie(t, t.s(19.0), Mood::Idle, false),
                };
                let label = row![bot, text("Orbie").size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground)].spacing(6).align_y(Alignment::Center).height(t.s(18.0));
                let mut col = column![label, body].spacing(4);
                // The files its turn changed: 16 px under the words.
                if let Some(at) = crate::timeline::card_in(&thread.messages, idx).filter(|_| !streaming) {
                    let card = self.changed_files(t, thread, at, width - 8.0);
                    let arrives = crate::anim::reveal(card, t.background, 8.0).rise(10.0).duration(0.26).id(key_of(&("message", thread_id, at)));
                    col = col.push(container(El::from(arrives)).padding(Padding { top: 12.0, ..Padding::ZERO }));
                }
                if !streaming {
                    // Always in sight, 6 px under the text (`AssistantMessageMeta`): fork from
                    // here, copy, quote it in the composer, then when the reply came.
                    let mut foot = Row::new().spacing(8).align_y(Alignment::Center).height(t.s(24.0));
                    foot = foot.push(mini(t, "git-fork", "Fork from this response", t.muted_foreground, Msg::ForkFrom(thread.id.clone(), idx)));
                    foot = foot.push(copy_mini(t, s, self.copied.as_deref(), "Copy message"));
                    foot = foot.push(mini(t, "reply", "Reply", t.muted_foreground, Msg::Reply(thread.id.clone(), idx)));
                    if let Some(at) = at {
                        foot = foot.push(time_of(t, *at, self.utc_offset));
                    }
                    col = col.push(container(foot).padding(Padding { top: 2.0, ..Padding::ZERO }));
                }
                container(col).padding([2, 4]).width(Length::Fill).into()
            }
            Message::Thinking { .. } => log_line(t, icon("brain", t.s(16.0), t.muted_foreground), log_words(t, "Thought", t.muted_foreground)).into(),
            Message::Tool { name, summary, is_error, .. } => {
                let ink = if *is_error { fade(t.error, 0.4) } else { t.muted_foreground };
                log_line(t, icon(tool_icon(name), t.s(16.0), ink), log_words(t, crate::timeline::label(name, summary, self.workplace(thread)), t.muted_foreground)).into()
            }
            // The web's error alert: tinted surface, the reason in the error's own ink.
            Message::Error { text: s } => container(
                row![container(icon("circle-alert", t.s(16.0), t.error)).center_y(t.s(BODY * BODY_LINE)), prose(t, polaris_core::go_on::readable(s)).size(t.s(BODY)).line_height(BODY_LINE).color(fade(t.error_text, 0.9)).width(Length::Fill)].spacing(8).align_y(Alignment::Start),
            )
            .padding([12, 14])
            .width(Length::Fill)
            .style(move |_| surface(t.error_surface, fade(t.error, 0.32), 12.0))
            .into(),
            Message::Worked { secs, .. } => self.turn_fold(t, format!("Worked for {}", duration(*secs)), false, Msg::Nothing),
        }
    }
}
