//! "Lineage" on the thread details card (`ThreadRelationshipsControl.tsx`): the conversation a
//! thread was forked from, with the way to merge it back there, the forks made of it, and the
//! agents its agent started for parts of its work.

use crate::app::*;
use crate::details::{self, ROW};
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::{Column, button, column, container, row, space, stack};
use iced::{Alignment, Color, Length, Padding, Task};
use polaris_core::lineage;
use polaris_core::model::*;

/// Rows a group shows at first, and how many more "Show more" brings.
const FIRST: usize = 6;
const PAGE: usize = 12;
/// The rows of a group scroll past this height, so that the card stays in reach.
const TALLEST: f32 = 216.0;

/// The groups of rows, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// The thread it came from, then its forks.
    Related,
    /// Agents at work.
    Active,
    /// Agents that are done.
    Previous,
}

/// What is unfolded in the section: all of it is back as at first when another thread is opened.
#[derive(Default)]
pub struct Lineage {
    thread: String,
    more: [usize; 3],
    previous: bool,
}

#[derive(Clone, Debug)]
pub enum LineageMsg {
    /// Open this thread itself, not the tab seen last beside it.
    Open(String),
    /// Hand what was said in this fork back to the thread it came from, and go there.
    Merge(String),
    /// Show more rows of a group.
    More(Group),
    /// Fold or unfold the agents that are done.
    TogglePrevious,
}

/// How a related thread or an agent is doing (`threadRelationshipStatusLabel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum How {
    Running,
    Waiting,
    Queued,
    Done,
    Failed,
    Stopped,
    Idle,
    /// It was deleted.
    Gone,
}

impl How {
    fn word(self) -> &'static str {
        match self {
            How::Running => "Running",
            How::Waiting => "Waiting",
            How::Queued => "Queued",
            How::Done => "Done",
            How::Failed => "Failed",
            How::Stopped => "Stopped",
            How::Idle => "Idle",
            How::Gone => "Deleted",
        }
    }

    fn ink(self, t: Tokens) -> Color {
        match self {
            How::Running | How::Waiting => t.info,
            How::Failed => t.error,
            How::Done => t.success,
            _ => fade(t.muted_foreground, 0.45),
        }
    }

    /// A thread's: that of its turn while one runs (`asks`: it waits for the user), else how its
    /// last one ended. What came along from the thread it was forked from does not count.
    fn of_thread(thread: &Thread, running: bool, asks: bool) -> How {
        if running {
            return if asks { How::Waiting } else { How::Running };
        }
        if !thread.queued.is_empty() {
            return How::Queued;
        }
        let own = &thread.messages[thread.fork.as_ref().map_or(0, |f| f.at.min(thread.messages.len()))..];
        let Some(from) = own.iter().rposition(Message::starts_turn) else { return How::Idle };
        let turn = &own[from..];
        if turn.iter().any(|m| matches!(m, Message::Error { .. })) {
            How::Failed
        } else if turn.len() == 1 || turn.iter().any(|m| matches!(m, Message::Worked { stopped: true, .. })) {
            How::Stopped
        } else {
            How::Done
        }
    }

    fn of_agent(status: SubStatus) -> How {
        match status {
            SubStatus::Running => How::Running,
            SubStatus::Completed => How::Done,
            SubStatus::Failed => How::Failed,
            SubStatus::Stopped => How::Stopped,
        }
    }
}

/// "12s", "3m 04s", "1h 02m" (`AgentElapsed.tsx`).
fn spent(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m {:02}s", secs / 60, secs % 60),
        _ => format!("{}h {:02}m", secs / 3600, secs % 3600 / 60),
    }
}

/// How many of `n` rows show, and how many the next click on "Show more" brings.
fn window(n: usize, more: usize) -> (usize, usize) {
    let shown = n.min(FIRST + more);
    (shown, (n - shown).min(PAGE))
}

/// The icon at a row's start with the dot that says how it is doing (`ThreadRelationshipIcon`):
/// 8 px with its rim, over the icon's lower corner and 4 px out of it.
fn mark<'a>(t: Tokens, face: El<'a>, how: How) -> El<'a> {
    let (w, h) = (t.s(20.0), t.s(24.0));
    let ink = how.ink(t);
    let dot = container(container(space().width(t.s(4.0)).height(t.s(4.0))).style(move |_| surface(ink, Color::TRANSPARENT, 99.0))).padding(t.s(2.0)).style(move |_| surface(t.card, Color::TRANSPARENT, 99.0));
    let face = container(container(face).center(t.s(16.0))).width(w).height(h).padding(Padding { top: t.s(4.0), ..Padding::ZERO });
    stack![face, container(dot).width(w).height(h).align_x(Alignment::End).align_y(Alignment::End)].into()
}

/// A word at a row's end.
fn aside<'a>(t: Tokens, words: impl iced::widget::text::IntoFragment<'a>, ink: Color) -> El<'a> {
    text(words).size(t.s(11.0)).color(ink).wrapping(Wrapping::None).into()
}

/// A row that opens something: its mark, its name, and `ends`, the words at its end. With
/// `arrow`, one shows ahead of them under the pointer.
fn line<'a>(t: Tokens, mark: El<'a>, title: &'a str, ends: &[String], arrow: bool, msg: Option<Msg>) -> El<'a> {
    let k = if msg.is_some() { 1.0 } else { 0.64 };
    let slot = || space().width(t.s(12.0));
    let mut parts = row![row![mark, fit(title, t.s(14.0)).font(uifont::medium()).color(fade(t.foreground, 0.85 * k)).width(Length::Fill)].spacing(6).align_y(Alignment::Center)];
    let mut over = row![space().width(Length::Fill)];
    if arrow {
        parts = parts.push(slot());
        over = over.push(icon("arrow-right", t.s(12.0), t.muted_foreground));
    }
    for word in ends {
        parts = parts.push(aside(t, word.clone(), fade(t.muted_foreground, k)));
        over = over.push(aside(t, word.clone(), Color::TRANSPARENT));
    }
    let face = iced::widget::hover(details::face(t, parts), details::face(t, over));
    let lit = if msg.is_some() { t.accent } else { Color::TRANSPARENT };
    crate::anim::hover(button(face).padding(0).width(Length::Fill).on_press_maybe(msg).style(|_, _| button::Style::default()), lit, 10.0).into()
}

impl App {
    /// The section for `thread`. `None`: it belongs to no other and its agent started none.
    pub(crate) fn lineage_section<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
        let all = &self.store.state.threads;
        let forks = lineage::forks(thread, all);
        // The agents newest first, as the forks are.
        let (active, previous): (Vec<&Subagent>, Vec<&Subagent>) = thread.subagents.iter().rev().partition(|s| s.status == SubStatus::Running);
        if thread.fork.is_none() && forks.is_empty() && thread.subagents.is_empty() {
            return None;
        }
        let open = Some(&self.lineage).filter(|l| l.thread == thread.id);
        let more = |group: Group| open.map_or(0, |l| l.more[group as usize]);

        let mut related: Vec<El<'a>> = vec![];
        if let Some(fork) = &thread.fork {
            related.push(self.source_row(t, thread, all.iter().find(|o| o.id == fork.from)));
        }
        related.extend(forks.into_iter().map(|o| {
            let how = How::of_thread(o, self.running.contains_key(&o.id), self.asks.contains_key(&o.id));
            let face = mark(t, icon("git-fork", t.s(16.0), t.muted_foreground).into(), how);
            let row = line(t, face, &o.title, &[how.word().to_owned()], true, Some(Msg::Lineage(LineageMsg::Open(o.id.clone()))));
            ui::tip(t, row, "Open fork in this chat", None, Position::Left)
        }));

        let running = active.len();
        let title = if running > 0 { format!("Lineage · {running} running") } else { "Lineage".to_owned() };
        let heading = container(text(title).size(t.s(11.0)).font(uifont::medium()).color(t.muted_foreground)).center_y(t.s(ROW)).padding([0, 6]);
        let mut col = Column::new().push(container(heading).padding(Padding { bottom: 4.0, ..Padding::ZERO }));
        col = col.push(rows(t, thread, related, Group::Related, more(Group::Related)));
        col = col.push(rows(t, thread, active.into_iter().map(|s| self.agent_row(t, thread, s)).collect(), Group::Active, more(Group::Active)));
        if !previous.is_empty() {
            let unfolded = open.is_some_and(|l| l.previous);
            let failed = previous.iter().filter(|s| s.status == SubStatus::Failed).count();
            let words = if unfolded { "Previous agents".to_owned() } else { format!("Previous agents ({})", previous.len()) };
            let accessory = (failed > 0).then(|| text(format!("{failed} failed")).size(t.s(10.0)).color(t.error_text).wrapping(Wrapping::None).into());
            col = col.push(crate::sidebar::section_head(t, words, crate::sidebar::Tone::Quiet, accessory, unfolded, Msg::Lineage(LineageMsg::TogglePrevious)));
            if unfolded {
                col = col.push(rows(t, thread, previous.into_iter().map(|s| self.agent_row(t, thread, s)).collect(), Group::Previous, more(Group::Previous)));
            }
        }
        Some(col.into())
    }

    /// The conversation `thread` was forked from (`source`, unless it was deleted), and the way
    /// to hand this one's talk back to it.
    fn source_row<'a>(&'a self, t: Tokens, thread: &'a Thread, source: Option<&'a Thread>) -> El<'a> {
        let up = |k: f32| -> El<'a> { icon("corner-left-up", t.s(16.0), fade(t.muted_foreground, k)).into() };
        let Some(source) = source else {
            let row = line(t, mark(t, up(0.64), How::Gone), "Source conversation", &[How::Gone.word().to_owned()], false, None);
            return ui::tip(t, row, "This related thread is unavailable", None, Position::Left);
        };
        let how = How::of_thread(source, self.running.contains_key(&source.id), self.asks.contains_key(&source.id));
        let open = line(t, mark(t, up(1.0), how), &source.title, &[], true, Some(Msg::Lineage(LineageMsg::Open(source.id.clone()))));
        let new = lineage::unmerged(source, thread, self.running.contains_key(&thread.id));
        let (hint, ink) = match &new {
            Ok(_) => (format!("Merge this conversation back into {}", source.title), t.muted_foreground),
            Err(why) => ((*why).to_owned(), fade(t.muted_foreground, 0.64)),
        };
        let lit = if new.is_ok() { t.accent } else { Color::TRANSPARENT };
        let merge = button(container(icon("git-merge", t.s(12.0), ink)).center(t.s(ROW)))
            .padding(0)
            .on_press_maybe(new.is_ok().then(|| Msg::Lineage(LineageMsg::Merge(thread.id.clone()))))
            .style(|_, _| button::Style::default());
        let rule = container(space().width(1).height(16)).style(move |_| surface(fade(t.foreground, 0.04), Color::TRANSPARENT, 0.0));
        row![
            container(ui::tip(t, open, "Open parent thread in this chat", None, Position::Left)).width(Length::Fill),
            rule,
            ui::tip(t, crate::anim::hover(merge, lit, 10.0), hint, None, Position::Left),
            container(aside(t, how.word(), t.muted_foreground)).padding(Padding { left: 4.0, right: 10.0, ..Padding::ZERO }),
        ]
        .align_y(Alignment::Center)
        .into()
    }

    /// An agent that the thread's agent started: a click shows what it does in the panel.
    fn agent_row<'a>(&'a self, t: Tokens, thread: &'a Thread, s: &'a Subagent) -> El<'a> {
        let how = How::of_agent(s.status);
        let face = mark(t, crate::icons::provider_logo(crate::pages::logo_id(thread.provider), t.s(16.0), t), how);
        let secs = s.ended_at.unwrap_or_else(now_secs).saturating_sub(s.started_at);
        let row = line(t, face, &s.title, &[spent(secs), how.word().to_owned()], false, Some(Msg::OpenSubagent(thread.id.clone(), s.id.clone())));
        let hint = crate::chat::sub_line(s).unwrap_or_else(|| "Open subagent in this chat".to_owned());
        ui::tip(t, row, hint, None, Position::Left)
    }

    pub(crate) fn lineage_update(&mut self, msg: LineageMsg) -> Task<Msg> {
        let here = self.active_thread.clone().unwrap_or_default();
        if self.lineage.thread != here {
            self.lineage = Lineage { thread: here, ..Lineage::default() };
        }
        match msg {
            LineageMsg::Open(id) => {
                // One with several agents would open on the tab seen last.
                self.crew_tab.remove(&id);
                return self.update_inner(Msg::SelectThread(id));
            }
            LineageMsg::Merge(fork) => match self.store.merge_back(&fork, self.running.contains_key(&fork)) {
                Ok(source) => return self.lineage_update(LineageMsg::Open(source)),
                Err(e) => self.failed("Could not merge back", e),
            },
            LineageMsg::More(group) => self.lineage.more[group as usize] += PAGE,
            LineageMsg::TogglePrevious => self.lineage.previous = !self.lineage.previous,
        }
        Task::none()
    }
}

/// A group's rows: the first of them, and the button that brings more.
fn rows<'a>(t: Tokens, thread: &Thread, all: Vec<El<'a>>, group: Group, more: usize) -> El<'a> {
    let (shown, next) = window(all.len(), more);
    let list = Column::with_children(all.into_iter().take(shown));
    let mut col = column![container(smooth_fit(t, list, key_of(&("lineage", &thread.id, group as usize)))).max_height(t.s(TALLEST))];
    if next > 0 {
        let ink = fade(t.muted_foreground, 0.7);
        let words = text(format!("Show {next} more")).size(t.s(14.0)).font(uifont::medium()).color(ink);
        col = col.push(details::press(t, row![container(icon("plus", t.s(16.0), ink)).center_x(t.s(16.0)), words], Some(Msg::Lineage(LineageMsg::More(group)))));
    }
    col.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(messages: Vec<Message>) -> Thread {
        Thread { messages: messages.into(), ..Thread::new("t".into(), "p".into(), ProviderKind::Claude, "t".into(), 1) }
    }

    #[test]
    fn a_related_thread_says_how_it_is_doing() {
        let user = || Message::User { text: "go".into(), attachments: vec![], at: None, steer: false };
        let said = || Message::Assistant { text: "done".into(), at: None };
        let worked = |stopped: bool| Message::Worked { secs: 2, stopped };
        let how = |t: &Thread| How::of_thread(t, false, false).word();
        let mut t = thread(vec![user(), said(), worked(false)]);
        assert_eq!((How::of_thread(&t, true, false), How::of_thread(&t, true, true)), (How::Running, How::Waiting));
        assert_eq!(how(&t), "Done");
        // All of it came along from the thread it was forked from.
        t.fork = Some(Fork { from: "s".into(), at: 3, detached: false });
        assert_eq!(how(&t), "Idle");
        t.messages.push(user());
        assert_eq!(how(&t), "Stopped", "a prompt that nothing came of");
        t.messages.extend([said(), worked(true)]);
        assert_eq!(how(&t), "Stopped");
        t.messages.extend([user(), Message::Error { text: "limit".into() }, worked(false)]);
        assert_eq!(how(&t), "Failed");
        t.queued.push(Queued { text: "next".into(), ..Default::default() });
        assert_eq!(how(&t), "Queued");
        assert_eq!(how(&thread(vec![])), "Idle");
    }

    #[test]
    fn a_long_group_comes_in_pages() {
        assert_eq!([window(0, 0), window(6, 0), window(7, 0), window(40, 0)], [(0, 0), (6, 0), (6, 1), (6, 12)]);
        assert_eq!([window(40, PAGE), window(40, 3 * PAGE)], [(18, 12), (40, 0)]);
    }

    #[test]
    fn an_agents_time_keeps_its_width() {
        assert_eq!([spent(0), spent(59), spent(64), spent(3725)], ["0s", "59s", "1m 04s", "1h 02m"]);
    }
}
