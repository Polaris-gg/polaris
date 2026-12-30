//! The chat: its header, the timeline of messages and work steps, the composer, and the
//! new-thread screen.
//!
//! Sizes, colors and wording are the Electron app's (`apps/web/src/components/chat/`), measured in
//! its window. What only this app has (several agents in a thread, isolation, snapshots, the usage
//! button, the pet) keeps its place, drawn in the same style.

use crate::anim::Band;
use crate::app::*;
use crate::bot::Mood;
use crate::citations::Place;
use crate::fit::fit;
use crate::fx;
use crate::icons::icon;
use crate::keys::{self, Action};
use crate::mdtable::Align;
use crate::named::{Apart, Span};
use crate::orb::Orb;
use crate::select::Sep;
use crate::split::SplitMsg;
use crate::terminals::TermMsg;
use crate::theme::Tokens;
use crate::thread_menu::{MenuMsg, MenuPage};
use crate::ui::{self, IconBtn, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::{Column, Row, button, canvas, column, container, markdown, mouse_area, row, space, stack, text_editor};
use iced::{Alignment, Background, Border, Color, Length, Padding, Shadow, Vector};
use polaris_core::model::*;
use polaris_core::unseen;
use std::cell::Cell;

/// The chat's column, which the messages and the composer share (the web's 46rem).
pub const LANE: f32 = 736.0;
/// The room the column keeps from the main area's edges, and the narrowest column the details
/// card stands beside (`ChatCanvas.tsx`).
const PAD: f32 = 20.0;
const LANE_MIN: f32 = 640.0;
/// The thread details card: its width, its distance from the window's edge, and the room the
/// chat keeps from it.
pub const DETAILS: f32 = 280.0;
pub const DETAILS_GAP: f32 = 12.0;
const DETAILS_CLEARANCE: f32 = 32.0;
/// The Electron window keeps a 6 px strip at its right edge free for resizing: the main area ends
/// there. Ours ends 2 px before the edge (the window's border), so 4 px are left to leave out.
pub const EDGE: f32 = 4.0;
const COMPOSER_RADIUS: f32 = 22.0;
/// How wide the grip at the left of a queued message is.
const GRIP: f32 = 28.0;
/// The body text of messages: 14 px on a 22.8 px line.
const BODY: f32 = 14.0;
const BODY_LINE: f32 = 22.8 / 14.0;

/// A work-log line's words: 14 px on a 22.75 px line (`text-sm leading-relaxed`).
const LOG_LINE: f32 = 1.625;

/// Offset that keeps thinking-line toggles apart from the step groups' in `expanded`.
const THINK_KEY: usize = 1_000_000;
/// Offset for an opened tool call in `expanded` (2_000_000 is the panel's steps, 3_000_000 a
/// turn's fold: `timeline::TURN_KEY`).
const TOOL_KEY: usize = 4_000_000;

/// Where the chat's column goes in a main area `room` wide: (left, width). It gets no wider than
/// `most`, and stays centered while the details card fits beside it, then moves left as far as it
/// must, then narrows (`chatCanvasLayout.ts`).
fn lane_frame(room: f32, details: bool, most: f32) -> (f32, f32) {
    let right = if details { room - DETAILS - DETAILS_GAP - DETAILS_CLEARANCE } else { room - PAD };
    let width = most.min(right - PAD).max(0.0);
    let left = ((room - width) / 2.0).min(right - width).max(PAD);
    (left, width)
}

/// The details card stands beside the chat only while a readable column fits next to it
/// (`threadDetailsCardLayout.ts`); with less room it opens from its button, over the chat.
fn details_fit(room: f32) -> bool {
    room - DETAILS - DETAILS_GAP - DETAILS_CLEARANCE - PAD >= LANE_MIN
}

/// "42s", "3m 12s", "1h 4m": how long a turn took or has been running.
pub(crate) fn duration(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
    }
}

/// Electron marks the inline project menu with a dotted underline.
struct ProjectUnderline(Color, bool);

impl canvas::Program<Msg> for ProjectUnderline {
    type State = ();

    fn draw(&self, _: &(), renderer: &iced::Renderer, _: &iced::Theme, bounds: iced::Rectangle, cursor: iced::mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let y = bounds.height - 2.0;
        if self.1 || cursor.is_over(bounds) {
            frame.fill_rectangle(iced::Point::new(0.0, y), iced::Size::new(bounds.width, 1.0), self.0);
        } else {
            let ink = Color { a: 0.4, ..self.0 };
            for x in (1..bounds.width as usize).step_by(4) {
                frame.fill(&canvas::Path::circle(iced::Point::new(x as f32, y), 1.0), ink);
            }
        }
        vec![frame.into_geometry()]
    }
}

/// The composer's top highlight on a dark theme (`dark:after:inset-shadow-2xs` on the outline in
/// `ComposerSurface.tsx`): one px of light just inside the top of the outline, following the
/// corners down. `1`: the card's corner radius.
struct Sheen(Color, f32);

impl canvas::Program<Msg> for Sheen {
    type State = ();

    fn draw(&self, _: &(), renderer: &iced::Renderer, _: &iced::Theme, bounds: iced::Rectangle, _: iced::mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        // The outline's inner edge, and the same edge one px lower: the light lies between them.
        let (w, r) = (bounds.width, (self.1 - 1.0).max(0.0));
        let k = r * 0.5523;
        let at = iced::Point::new;
        let light = canvas::Path::new(|b| {
            b.move_to(at(1.0, 1.0 + r));
            b.bezier_curve_to(at(1.0, 1.0 + r - k), at(1.0 + r - k, 1.0), at(1.0 + r, 1.0));
            b.line_to(at(w - 1.0 - r, 1.0));
            b.bezier_curve_to(at(w - 1.0 - r + k, 1.0), at(w - 1.0, 1.0 + r - k), at(w - 1.0, 1.0 + r));
            b.line_to(at(w - 1.0, 2.0 + r));
            b.bezier_curve_to(at(w - 1.0, 2.0 + r - k), at(w - 1.0 - r + k, 2.0), at(w - 1.0 - r, 2.0));
            b.line_to(at(1.0 + r, 2.0));
            b.bezier_curve_to(at(1.0 + r - k, 2.0), at(1.0, 2.0 + r - k), at(1.0, 2.0 + r));
            b.close();
        });
        frame.fill(&light, self.0);
        vec![frame.into_geometry()]
    }
}

/// A hairline as wide as its place.
fn hairline<'a>(color: Color) -> El<'a> {
    ui::rule_of(color)
}

/// A button without a face of its own: it lights up under the pointer.
pub(crate) fn quiet<'a>(content: impl Into<El<'a>>, msg: impl Into<Option<Msg>>, hover: Color, radius: f32) -> crate::anim::Hover<'a, Msg, iced::Theme, iced::Renderer> {
    let msg = msg.into();
    let lit = if msg.is_some() { hover } else { Color::TRANSPARENT };
    let face = button(content).padding(0).on_press_maybe(msg).style(move |theme: &iced::Theme, _| button::Style { text_color: theme.palette().text, border: Border { radius: radius.into(), ..Default::default() }, snap: false, ..button::Style::default() });
    crate::anim::hover(face, lit, radius)
}

/// One of the three layout switches in the title bar (`PanelLayoutControls.tsx`): 28 px, 10 px
/// corners, shown pressed while what it opens is open.
fn bar_toggle<'a>(t: Tokens, name: &str, hint: &'a str, keys: Option<&'static str>, on: bool, msg: Msg) -> El<'a> {
    let face = quiet(container(icon(name, t.s(16.0), fade(t.foreground, 0.8))).center(t.s(28.0)), msg, t.accent, 10.0).selected(on, t.accent, None);
    ui::tip(t, face, hint, keys, Position::Bottom)
}

/// A 24 px icon button of a message: copy, open the diff.
pub(crate) fn mini<'a>(t: Tokens, name: &str, hint: &'a str, ink: Color, msg: Msg) -> El<'a> {
    let face = quiet(container(icon(name, t.s(12.0), ink)).center(t.s(24.0)), msg, t.accent, 8.0);
    ui::tip(t, face, hint, None, Position::Top)
}

/// "Edit from here" under a prompt: the thread goes back to before it (`rewind.rs`). While a
/// turn runs it is there and does nothing, as the Electron app's disabled button.
fn edit_mini<'a>(t: Tokens, thread_id: &str, idx: usize, free: bool) -> El<'a> {
    if free {
        return mini(t, "undo-2", "Edit from here", t.muted_foreground, Msg::Rewind(crate::rewind::RewindMsg::Ask(thread_id.to_owned(), idx)));
    }
    ui::tip(t, container(icon("undo-2", t.s(12.0), fade(t.muted_foreground, 0.64))).center(t.s(24.0)), "Edit from here", None, Position::Top)
}

/// Copies `words`; a check while they are the last thing copied.
pub(crate) fn copy_mini<'a>(t: Tokens, words: &str, copied: Option<&str>, hint: &'a str) -> El<'a> {
    if copied == Some(words) {
        mini(t, "check", "Copied", t.primary_text, Msg::CopyText(words.to_owned()))
    } else {
        mini(t, "copy", hint, t.muted_foreground, Msg::CopyText(words.to_owned()))
    }
}

/// A 24 px switch on a block of a reply: lit while it is on (the web's pressed `icon-xs` button).
fn press_mini<'a>(t: Tokens, name: &str, hint: &'a str, on: bool, msg: Msg) -> El<'a> {
    let ink = if on { t.foreground } else { t.muted_foreground };
    let face = quiet(container(icon(name, t.s(12.0), ink)).center(t.s(24.0)), msg, t.accent, 8.0).selected(on, t.muted, None);
    ui::tip(t, face, hint, None, Position::Top)
}

/// What Enter does in the composer. `held`: with Ctrl or ⌘, which send the other way while a turn
/// runs (`alternateModifier`). `breaks`: alone it begins a new line, and it takes those to send at
/// all. `first`: nothing was sent in the thread yet.
fn on_enter(held: bool, breaks: bool, first: bool) -> Msg {
    match (held, breaks) {
        (false, true) => Msg::NewLine,
        (true, false) if first => Msg::SendAway,
        (true, false) => Msg::SendOther,
        (false, false) | (true, true) => Msg::Send,
    }
}

/// A time of day as the timeline shows it: "5:50 PM", or as the settings have it.
pub(crate) fn clock(at: u64, offset: i64) -> String {
    polaris_core::clock::time(at.saturating_add_signed(offset))
}

/// When a message was sent, as its footer shows it.
fn time_of<'a>(t: Tokens, at: u64, offset: i64) -> El<'a> {
    text(clock(at, offset)).size(t.s(12.0)).line_height(16.0 / 12.0).color(t.muted_foreground).into()
}

/// `content` with `actions` in a 24 px row under it that only shows while the pointer is over
/// either (the web's hover-revealed message actions). The row keeps its place when hidden.
fn with_actions<'a>(content: impl Into<El<'a>>, actions: El<'a>, gap: f32, right: bool) -> El<'a> {
    let base = column![content.into(), space().height(gap + 24.0)];
    let mut shown = container(actions).width(Length::Fill).height(Length::Fill).align_y(Alignment::End);
    if right {
        shown = shown.align_x(Alignment::End);
    }
    iced::widget::hover(base, shown)
}

/// The words of a line across the timeline.
fn small<'a>(t: Tokens, words: impl iced::widget::text::IntoFragment<'a>, ink: Color) -> iced::widget::Text<'a> {
    text(words).size(t.s(11.0)).line_height(1.5).color(ink)
}

/// A line across the timeline with a word in its middle (`TimelineSystemDivider.tsx`): what
/// happened to the conversation at this point. `more` stands after the word. With `open`, the
/// word is a button.
fn divider<'a>(t: Tokens, name: &str, ink: Color, label: &'a str, more: Option<El<'a>>, hint: &'a str, open: Option<Msg>) -> El<'a> {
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
fn agent_ink(t: Tokens, p: ProviderKind) -> Color {
    match p {
        ProviderKind::Claude => crate::pages::CLAUDE,
        ProviderKind::Antigravity => Color::from_rgb8(0x5b, 0x87, 0xbf),
        ProviderKind::Acp => t.muted_foreground,
        _ => t.foreground,
    }
}

/// Where the user stopped a turn (`V2LifecycleRow.tsx`). `early`: before anything had come.
fn stopped_divider<'a>(t: Tokens, early: bool) -> El<'a> {
    let how = if early { "·\u{a0}Run interrupted before provider start" } else { "·\u{a0}Run interrupted by user" };
    divider(t, "x", t.error, "Run interrupted", Some(small(t, how, fade(t.error, 0.7)).into()), "", None)
}

/// "Steer" over a message sent to steer the running turn (`UserMessageIntentMarker` in
/// `MessagesTimeline.tsx`): at the right, an arrow and the word.
fn steer_mark<'a>(t: Tokens) -> El<'a> {
    let words = row![icon("redo-2", t.s(12.0), t.muted_foreground), text("Steer").size(t.s(12.0)).line_height(1.0).color(t.muted_foreground)].spacing(4).align_y(Alignment::Center);
    let mark = ui::tip(t, words, "Steered the active turn", None, Position::Top);
    container(mark).width(Length::Fill).align_x(Alignment::End).padding(Padding { right: 4.0, ..Padding::ZERO }).into()
}

/// One line of the work log (`WorkLogLine` in `WorkLog.tsx`): an icon in a 24 px slot, 6 px, then
/// what happened. The icon keeps to the first line of words that wrap.
fn log_line<'a>(t: Tokens, lead: impl Into<El<'a>>, label: impl Into<El<'a>>) -> Row<'a, Msg> {
    row![container(lead).center_x(t.s(24.0)).center_y(t.s(24.0)), label.into()].spacing(6).align_y(Alignment::Start)
}

/// The words of a work-log line, in whatever colour their place gives them. Long ones go on to
/// the next lines instead of being cut.
fn log_text<'a>(t: Tokens, words: impl Into<String>) -> iced::widget::Text<'a> {
    text(words.into()).size(t.s(BODY)).line_height(LOG_LINE).wrapping(Wrapping::WordOrGlyph)
}

/// What keeps a 22.75 px line of words in the middle of its 24 px row.
const LOG_PAD: Padding = Padding { top: 0.6, bottom: 0.6, left: 0.0, right: 0.0 };

/// The label of a work-log line in the quiet colour, as wide as its place.
fn log_words<'a>(t: Tokens, words: impl Into<String>, color: Color) -> El<'a> {
    container(log_text(t, words).color(color).width(Length::Fill)).padding(LOG_PAD).width(Length::Fill).into()
}

/// The fill behind selected text (`::selection`: `--primary-selection`, the primary at 28 %).
fn mark(t: Tokens) -> Color {
    fade(t.primary, 0.28)
}

/// Text in one style that the pointer can select, in the interface font.
pub(crate) fn prose<'a>(t: Tokens, content: impl Into<std::borrow::Cow<'a, str>>) -> crate::select::Rich<'a, std::convert::Infallible, Msg> {
    crate::select::plain(content, mark(t)).font(uifont::current())
}

/// The mark at the end of a row that opens (`WorkEntryLogRow`): 12 px in a 16 px slot.
fn chevron<'a>(t: Tokens, open: bool) -> El<'a> {
    container(icon(if open { "chevron-down" } else { "chevron-right" }, t.s(12.0), fade(t.muted_foreground, 0.7))).center_x(t.s(16.0)).center_y(t.s(24.0)).into()
}

/// What the user answered, if this step asked them something.
fn answers_to<'a>(thread: &'a Thread, m: &Message) -> Option<&'a Answered> {
    let Message::Tool { id, .. } = m else { return None };
    thread.answered.iter().find(|a| a.id == *id)
}

/// The words of a step that asked the user something: what it asked and, brighter, what was
/// answered, each on its part of one line. Opened, its list says the answers.
fn answered_words<'a>(t: Tokens, a: &Answered, open: bool) -> El<'a> {
    let words = |said: String, ink: Color| fit(said, t.s(BODY)).line(t.s(BODY) * LOG_LINE).color(ink);
    let ink = if open { t.muted_foreground } else { t.foreground };
    container(crate::fit::pair(words(a.asked(), t.muted_foreground), words(a.given(), ink), 6.0)).padding(LOG_PAD).width(Length::Fill).into()
}

/// Each question with the answer under it (`QuestionAnswerHistory`).
fn answered_list<'a>(t: Tokens, a: &'a Answered) -> El<'a> {
    let words = |said: &'a str| prose(t, said.trim()).size(t.s(BODY)).line_height(BODY_LINE).color(t.muted_foreground);
    let mut list = Column::new().spacing(8);
    for (question, answer) in &a.pairs {
        list = list.push(column![words(question), container(words(answer)).padding(Padding { left: 12.0, ..Padding::ZERO })].spacing(4));
    }
    container(list).padding(Padding { top: 8.0, bottom: 4.0, left: 30.0, right: 2.0 }).width(Length::Fill).into()
}

/// What a tool call was given and what came back (`buildToolCallExpandedBody`), in the code font
/// under its row: the call, unless the row says it already, then the first of the output.
fn step_details<'a>(t: Tokens, given: &str, output: Option<&str>, said: &str) -> El<'a> {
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

impl App {
    // --------------------------------------------------------------- the pane

    pub(crate) fn chat_pane<'a>(&'a self, t: Tokens) -> El<'a> {
        let Some(thread) = self.active_thread.as_deref().and_then(|id| self.thread(id)) else {
            // `NoActiveThreadState.tsx`
            let words = column![
                text("Pick a thread to continue").size(t.s(20.0)).font(uifont::semibold()),
                text("Select an existing thread or create a new one to get started.").size(t.s(14.0)).color(t.muted_foreground),
            ]
            .spacing(8)
            .align_x(Alignment::Center);
            let head: El<'a> = text("No active thread").size(t.s(12.0)).color(fade(t.muted_foreground, 0.5)).into();
            return column![self.bar(t, head, space().into()), ui::line(t), container(words).center(Length::Fill)].into();
        };
        let project = self.project(&thread.project_id);
        let docked = project.filter(|_| self.settings().show_right_panel);
        let panel = |p| self.right_panel(t, p, thread, self.panel_switches(t, thread, project));
        if let Some(p) = docked.filter(|_| self.panel.maximized) {
            return panel(p);
        }
        // One thread or two side by side (`split.rs`), from the left.
        let mut sides = vec![thread];
        if let Some(other) = self.beside_thread() {
            sides.insert(if self.beside.as_ref().is_some_and(|b| b.left) { 0 } else { 1 }, other);
        }
        let last = sides.len() - 1;
        let sides = sides.into_iter().enumerate().map(|(i, th)| (key_of(&th.id), self.has_focus(th), self.chat_side(t, th, i == 0, i == last, docked.is_some()))).collect();
        let look = crate::split::Look { paper: t.background, line: t.border, mark: t.primary, bar: t.s(BAR), fades: self.backdrop().is_none() && self.glass().is_none() };
        // The window's own buttons lie over the title bars of two: they belong to neither.
        let corners: El<'a> = match last {
            0 => space().into(),
            _ => {
                let all = Row::new().push(self.sidebar_hidden().then(|| self.sidebar_switch(t))).push(space::horizontal()).push(docked.is_none().then(|| caption_buttons(t)));
                container(all.align_y(Alignment::Center)).center_y(t.s(BAR)).width(Length::Fill).into()
            }
        };
        let line = row![stack![crate::split::panes(sides, look), corners]];
        // The right panel is as tall as the window: the end of the title bar is its own, with its
        // tabs, the layout switches and the window's buttons.
        let Some(p) = docked else { return stack![line].into() };
        let width = self.panel_width() + EDGE + 1.0;
        // The handle lies over the panel's left line, 4 px to each side of it.
        let handle = container(self.panel_handle(t)).width(Length::Fill).height(Length::Fill).align_x(Alignment::End).padding(Padding { right: width - 4.0, ..Padding::ZERO });
        stack![line.push(container(panel(p)).width(width).height(Length::Fill)), handle].into()
    }

    /// One thread's chat: its title bar, the messages over the composer, and its terminals.
    /// `first`, `last`: nothing stands left of it, nothing right of it but the right panel.
    fn chat_side<'a>(&'a self, t: Tokens, thread: &'a Thread, first: bool, last: bool, docked: bool) -> El<'a> {
        let project = self.project(&thread.project_id);
        let running = self.running.contains_key(&thread.id);
        let lead = self.store.state.lead_of(&thread.id);
        let (left, width, right) = self.lane(project.is_some());
        let place = move |el: El<'a>| -> El<'a> { container(container(el).width(width)).padding(Padding { left, right, ..Padding::ZERO }).width(Length::Fill).into() };
        // Another one has the focus: the composer is only looked at until it is pressed.
        let asleep = !self.has_focus(thread);

        let main: El<'a> = if thread.messages.is_empty() {
            crate::split::resting(self.draft_screen(t, thread, project, running, width, &place), asleep)
        } else {
            let rows = self.timeline(t, thread, width);
            // Its text can be selected (`select.rs`): the area is what scrolls.
            let list = crate::select::area(key_of(&thread.id), place(rows.padding(Padding { top: 16.0, bottom: 8.0, ..Padding::ZERO }).into())).on_select(Msg::Selected);
            let mut body = Column::new();
            if let Some(strip) = self.crew_strip(t, thread) {
                body = body.push(strip);
            }
            let composer = crate::split::resting(self.composer(t, thread, project, running, width, true), asleep);
            let composer = container(place(composer)).padding(Padding { top: 8.0, bottom: 19.0, ..Padding::ZERO });
            let feed = self.feed(t, thread, smooth(t, list, key_of(&thread.id), true), composer.into(), &place);
            let room = iced::Size { height: self.window.height - self.drawer_room(lead), ..self.window };
            crate::minimap::minimap(t, body.push(feed).into(), thread, key_of(&thread.id), left, room, !self.covered())
        };
        // The window's corners over these bars: with two, their buttons lie on top (`chat_pane`).
        let alone = first && last;
        let corner = |at: bool| if !at { Corner::Else } else if alone { Corner::Here } else { Corner::Kept };
        let bar = self.bar_line(t, self.crumbs(t, thread, project, running), self.chat_switches(t, thread, project, docked, last, !alone), corner(first), corner(last && !docked));
        // The terminals are under the chat, over its whole width.
        column![bar, self.under_details(t, project, main)].push(self.drawer(t, lead)).width(Length::Fill).into()
    }

    /// The right panel is docked beside the chat.
    fn docked(&self) -> bool {
        self.settings().show_right_panel && self.active_thread.as_deref().and_then(|id| self.thread(id)).is_some_and(|th| self.project(&th.project_id).is_some())
    }

    /// The room for the chat, or for two of them, as the Electron app counts it: the main area
    /// without the right panel.
    pub(crate) fn chat_area(&self) -> f32 {
        let panel = if self.docked() { self.panel_width() } else { 0.0 };
        (self.main_row() - panel).max(0.0)
    }

    /// How wide that is here. It ends 4 px later than in the Electron app, except beside the
    /// panel, which starts 1 px earlier.
    pub(crate) fn chat_width(&self) -> f32 {
        self.chat_area() + if self.docked() { -1.0 } else { EDGE }
    }

    /// The room of one thread's chat.
    pub(crate) fn chat_room(&self) -> f32 {
        if self.split_shown() { crate::split::half(self.chat_width()) } else { self.chat_area() }
    }

    /// The details card has room beside the chat; otherwise its switch opens it over the chat.
    pub(crate) fn details_fit(&self) -> bool {
        !self.split_shown() && details_fit(self.chat_room())
    }

    /// The details card is in sight beside the chat: it is switched on, it fits, and there is a
    /// project to tell about.
    pub(crate) fn details_shown(&self, with_project: bool) -> bool {
        with_project && self.settings().show_details && self.details_fit()
    }

    /// The chat's column in the main area, or in its half of that: (left padding, width, right
    /// padding).
    pub(crate) fn lane(&self, with_project: bool) -> (f32, f32, f32) {
        let room = self.chat_room();
        let (left, width) = lane_frame(room, self.details_shown(with_project), self.settings().chat_width.most());
        // Our main area starts 1 px further right than the Electron one.
        let (left, whole) = if self.split_shown() { (left, room) } else { ((left - 1.0).max(0.0), self.chat_width()) };
        (left, width, (whole - left - width).max(0.0))
    }

    /// The chat with the thread details card floating at its top right, when that is on.
    fn under_details<'a>(&'a self, t: Tokens, project: Option<&'a Project>, main: El<'a>) -> El<'a> {
        let main = stack![container(main).width(Length::Fill).height(Length::Fill)];
        match project.filter(|_| self.details_shown(true)) {
            Some(p) => {
                let edge = if self.docked() { 0.0 } else { EDGE + 1.0 };
                let card = container(crate::anim::reveal(self.details_card(t, p), t.background, 22.0).rise(4.0).duration(0.18))
                    .width(Length::Fill)
                    .align_x(Alignment::End)
                    .padding(Padding { top: DETAILS_GAP, right: DETAILS_GAP + edge, ..Padding::ZERO });
                main.push(card).into()
            }
            None => main.into(),
        }
    }

    // ------------------------------------------------------------- the header

    /// The title bar's left side (`ChatHeader.tsx`): the thread's live bot, then project / thread,
    /// each a button.
    fn crumbs<'a>(&'a self, t: Tokens, thread: &'a Thread, project: Option<&'a Project>, running: bool) -> El<'a> {
        let calm = self.settings().calm;
        let pname = project.map_or("?", |p| p.name.as_str());
        let mood = mood_for(running, thread.updated_at);
        let live = tinted_bot(t, pname, t.s(30.0), mood, !calm, effort_tone(t, Some(thread.level())));
        // An added agent shows the title of the thread it joined.
        let lead = self.store.state.lead_of(&thread.id);
        let title = self.thread(lead).map_or(thread.title.as_str(), |l| l.title.as_str());
        let draft = thread.messages.is_empty() && self.store.state.movable_draft(&thread.id);
        let size = t.s(14.0);
        let crumb = |face: El<'a>, msg: Msg, hint: String| -> El<'a> { ui::tip(t, quiet(container(face).center_y(t.s(24.0)).padding([0, 4]), msg, t.accent, 6.0), hint, None, Position::Bottom) };
        let project_crumb: El<'a> = match project {
            Some(p) => crumb(
                row![project_bot(t, &p.name, t.s(15.0), Mood::Idle, false), fit(p.name.as_str(), size).font(uifont::medium()).color(t.muted_foreground)].spacing(6).align_y(Alignment::Center).into(),
                Msg::NewThread(p.id.clone()),
                format!("New thread in {}", p.name),
            ),
            None => container(text(pname).size(size).font(uifont::medium()).color(t.muted_foreground)).padding([0, 4]).into(),
        };
        let slash = text("/").size(size).color(t.muted_foreground);
        let thread_crumb: El<'a> = if draft {
            container(fit("New thread", size).font(uifont::medium()).color(t.foreground)).padding([0, 4]).into()
        } else if let Some(field) = self.name_field(t, lead, true) {
            container(field).max_width(t.s(320.0)).into()
        } else {
            // The chevron only shows under the pointer; its place is kept.
            let ink = if self.names.wanted(lead) { ui::fade(t.foreground, 0.55) } else { t.foreground };
            let words = row![fit(title, size).font(uifont::medium()).color(ink), space().width(t.s(18.0))].align_y(Alignment::Center);
            let chevron = container(icon("chevron-down", t.s(14.0), t.muted_foreground)).width(Length::Fill).height(Length::Fill).align_x(Alignment::End).align_y(Alignment::Center);
            let title = crumb(iced::widget::hover(words, chevron), Msg::ThreadMenu(MenuMsg::OverChat(thread.id.clone())), "Thread actions".to_owned());
            let title = mouse_area(title).on_right_press(Msg::ThreadMenu(MenuMsg::Open(thread.id.clone(), MenuPage::Main)));
            let here = self.has_focus(thread);
            crate::anim::probe(title, move |r| if here { Msg::PillAt(PopupKind::Thread, r) } else { Msg::Split(SplitMsg::Pill(PopupKind::Thread, r)) })
        };
        // 12 px between the crumbs; the buttons' own 4 px sides are part of it.
        row![live, space().width(4), project_crumb, space().width(4), slash, space().width(4), thread_crumb].align_y(Alignment::Center).into()
    }

    /// The switch for the thread details, pressed while they show. Where the card has no room
    /// beside the chat it opens over it, under this button.
    fn details_toggle<'a>(&'a self, t: Tokens, thread: &Thread) -> El<'a> {
        let here = self.has_focus(thread);
        let on = if self.details_fit() { self.settings().show_details } else { here && self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Details) };
        let at = move |r| if here { Msg::PillAt(PopupKind::Details, r) } else { Msg::Split(SplitMsg::Pill(PopupKind::Details, r)) };
        crate::anim::probe(bar_toggle(t, "square-menu", "Toggle thread details", None, on, Msg::Toggle(Flag::Details)), at)
    }

    /// The switch for a thread's terminals.
    fn drawer_toggle<'a>(&'a self, t: Tokens, thread: &Thread, project: Option<&'a Project>) -> Option<El<'a>> {
        let open = self.drawer_open(self.store.state.lead_of(&thread.id));
        project.filter(|p| p.remote.is_none()).map(|_| bar_toggle(t, "panel-bottom", "Toggle terminal drawer", keys::hint(Action::Terminal), open, Msg::Term(TermMsg::Flip)))
    }

    fn panel_toggle<'a>(&'a self, t: Tokens) -> El<'a> {
        bar_toggle(t, "panel-right", "Toggle right panel", keys::hint(Action::RightPanel), self.settings().show_right_panel, Msg::Toggle(Flag::RightPanel))
    }

    /// The right side of a chat's title bar: the switches for thread details, the terminals, and
    /// the right panel. Beside that one the last two stand in its bar. One of two threads side by
    /// side can be closed.
    fn chat_switches<'a>(&'a self, t: Tokens, thread: &Thread, project: Option<&'a Project>, docked: bool, last: bool, split: bool) -> El<'a> {
        let line = Row::new().spacing(4).align_y(Alignment::Center).push(project.map(|_| self.details_toggle(t, thread)));
        let line = if docked { line } else { line.push(self.drawer_toggle(t, thread, project)).push(project.filter(|_| last).map(|_| self.panel_toggle(t))) };
        line.push(split.then(|| bar_toggle(t, "x", "Close this side", None, false, Msg::Split(SplitMsg::Close)))).into()
    }

    /// The same in the right panel's bar, where the first lets the panel fill the main area.
    fn panel_switches<'a>(&'a self, t: Tokens, thread: &Thread, project: Option<&'a Project>) -> El<'a> {
        let (name, hint) = if self.panel.maximized { ("minimize-2", "Restore panel size") } else { ("maximize-2", "Maximize panel") };
        let grows = bar_toggle(t, name, hint, None, self.panel.maximized, Msg::Panel(crate::panel::PanelMsg::Maximize));
        Row::new().spacing(4).align_y(Alignment::Center).push(grows).push(self.drawer_toggle(t, thread, project)).push(self.panel_toggle(t)).into()
    }

    // --------------------------------------------------------- the new thread

    /// A new thread (`DraftHeroHeadline.tsx`): the question and the composer together, a little
    /// above the middle.
    fn draft_screen<'a>(&'a self, t: Tokens, thread: &'a Thread, project: Option<&'a Project>, running: bool, width: f32, place: &dyn Fn(El<'a>) -> El<'a>) -> El<'a> {
        let calm = self.settings().calm;
        let pname = project.map_or("?", |p| p.name.as_str());
        let computer = project.is_some_and(|p| p.computer);
        let movable = self.movable(&thread.id);
        let size = t.s(if width < 620.0 { 24.0 } else { 30.0 });
        let picker = |label: String, font_size: f32, font: iced::Font| -> El<'a> {
            let open = self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::DraftProject);
            let underline = canvas(ProjectUnderline(t.foreground, open)).width(Length::Fill).height(Length::Fill);
            let title = text(label).size(font_size).font(font).wrapping(Wrapping::None);
            let trigger = button(stack![title, underline]).padding(0).on_press(Msg::OpenPopup(PopupKind::DraftProject)).flat(None, Color::TRANSPARENT, t.foreground, 4.0);
            crate::anim::probe(trigger, |r| Msg::PillAt(PopupKind::DraftProject, r))
        };
        let question: El<'a> = if computer {
            text("What should we work on?").size(size).into()
        } else {
            let prefix = if calm { "What’s next in" } else { "What should we build in" };
            let name = ellipsize(pname, 16);
            let project_name: El<'a> = if movable { picker(name, size, uifont::medium()) } else { text(name).size(size).font(uifont::medium()).into() };
            let end = row![project_name, text("?").size(size)].spacing(0).align_y(Alignment::Center);
            let required = (prefix.chars().count() + pname.chars().count().min(16)) as f32 * size * 0.56 + 60.0;
            if width < required {
                column![text(prefix).size(size), end].spacing(4).align_x(Alignment::Center).into()
            } else {
                row![text(prefix).size(size), end].spacing(8).align_y(Alignment::Center).into()
            }
        };
        let below: El<'a> = if thread.seed.is_some() {
            container(text("A summary of the earlier chat goes with your first message").size(t.s(14.0)).color(t.muted_foreground)).center_y(t.s(20.0)).into()
        } else if let Some(p) = project.filter(|p| p.roblox) {
            let setup = row![icon("box", t.s(14.0), t.muted_foreground), text("Connect Roblox Studio").size(t.s(14.0)).font(uifont::medium()).color(t.muted_foreground)].spacing(6).align_y(Alignment::Center);
            quiet(container(setup).center_y(t.s(20.0)).padding([0, 6]), Msg::Roblox(crate::roblox_view::RobloxMsg::Open(p.id.clone())), t.accent, 6.0).into()
        } else if !movable {
            space().height(0).into()
        } else if computer {
            picker("Choose a project".into(), t.s(14.0), uifont::medium())
        } else {
            quiet(container(text("or start without a project").size(t.s(14.0)).font(uifont::medium()).color(t.muted_foreground)).center_y(t.s(20.0)).padding([0, 6]), Msg::ComputerThread(true), t.accent, 6.0).into()
        };
        let heading = column![container(question).center_y(size * 1.2), below].spacing(10).align_x(Alignment::Center);
        let heading = crate::anim::reveal(heading, t.background, 0.0).rise(10.0).duration(0.3);
        let block = column![container(heading).center_x(Length::Fill), self.composer(t, thread, project, running, width, false)].spacing(18);
        // The Electron app puts the block 52 px above the middle: equal room over and under it,
        // and 104 px more under. The pet stands in the room over it, on the heading.
        let pet = container(self.hero_pet(t, thread)).center_x(Length::Fill).height(Length::Fill).align_y(Alignment::End).padding(Padding { bottom: 22.0, ..Padding::ZERO }).clip(true);
        let main: El<'a> = column![place(pet.into()), place(block.into()), space().height(Length::Fill), space().height(104)].into();
        match self.crew_strip(t, thread) {
            Some(strip) => column![strip, main].into(),
            None => main,
        }
    }

    // ----------------------------------------------------------- the timeline

    /// The first message of a thread that its timeline shows; the ones before it are to be asked for.
    fn shown_from(&self, thread: &Thread) -> usize {
        thread.messages.len().saturating_sub(self.limits.get(&thread.id).copied().unwrap_or(60))
    }

    /// The rows of a thread's timeline from the message at `start` on.
    fn timeline_rows(&self, thread: &Thread, start: usize) -> Vec<crate::timeline::Row> {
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
    fn timeline<'a>(&'a self, t: Tokens, thread: &'a Thread, width: f32) -> Column<'a, Msg> {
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
    fn mark_divider<'a>(&'a self, t: Tokens, thread: &'a Thread, mark: &crate::timeline::ForkMark) -> El<'a> {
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
    fn plan_card<'a>(&'a self, t: Tokens, thread: &'a Thread, at: usize, width: f32) -> El<'a> {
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
    fn subagent_rows<'a>(&'a self, t: Tokens, thread: &'a Thread, range: &std::ops::Range<usize>, open: bool, toggle: Msg) -> El<'a> {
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
    fn turn_fold<'a>(&self, t: Tokens, label: String, open: bool, toggle: Msg) -> El<'a> {
        let words = |ink: Color| -> El<'a> {
            let mark = icon(if open { "chevron-down" } else { "chevron-right" }, t.s(14.0), ink);
            container(row![text(label.clone()).size(t.s(BODY)).line_height(LOG_LINE).color(ink), mark].spacing(4).align_y(Alignment::Center)).padding([0, 4]).into()
        };
        let face = quiet(iced::widget::hover(words(t.muted_foreground), words(t.foreground)), toggle, Color::TRANSPARENT, 6.0);
        column![container(face).padding(Padding { top: 4.0, bottom: 8.0, ..Padding::ZERO }), hairline(fade(t.border, 0.6))].into()
    }

    /// The activity orb for what `thread` is doing (`ActivityOrb.tsx`), 20 px, in the first
    /// colour of its reasoning level's beam, or the theme's own where the level has none.
    fn activity_orb<'a>(&self, t: Tokens, thread: &Thread, thinking: bool) -> El<'a> {
        let (look, _) = self.thread_orb(thread, thinking);
        let ink = match fx::tier_for(Some(thread.level())) {
            fx::Tier::None | fx::Tier::Neutral => None,
            tier => fx::ink(tier, t.dark),
        };
        canvas(Orb { look, color: ink.unwrap_or(t.primary), speed: 1.0 }).width(t.s(20.0)).height(t.s(20.0)).into()
    }

    /// The running turn's head (`WorkingTimelineRow`), under its prompt: the orb for what the
    /// agent is doing, then how long it has been at it, over a hairline. In calm mode the words
    /// stand alone.
    fn working_head<'a>(&self, t: Tokens, thread: &Thread) -> El<'a> {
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
    fn work_summary<'a>(&'a self, t: Tokens, items: &'a [Message], toggle: Msg) -> El<'a> {
        let (name, label) = crate::timeline::summary(items);
        let line = log_line(t, icon(name, t.s(16.0), t.muted_foreground), log_words(t, label, t.muted_foreground));
        quiet(container(line).padding([2, 2]).width(Length::Fill), toggle, Color::TRANSPARENT, 6.0).into()
    }

    /// The running turn's line for its latest steps (`LiveWorkEntryTimelineRow`): what the one it
    /// shows does, with a band of light crossing the words. A click lists the steps.
    fn work_live<'a>(&'a self, t: Tokens, thread: &'a Thread, at: usize, toggle: Msg) -> El<'a> {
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
            _ => clip_chars(&crate::timeline::live_label(m), 600),
        };
        let label = crate::anim::sweep(log_text(t, words), Band::Shine, t.muted_foreground, t.foreground).still(self.settings().calm);
        let line = log_line(t, icon(name, t.s(16.0), t.muted_foreground), container(label).padding(LOG_PAD));
        quiet(container(line).padding([2, 2]).width(Length::Fill), toggle, Color::TRANSPARENT, 6.0).into()
    }

    /// Where the agent summed the talk up to make room for more (`ContextCompactionTimelineRow`):
    /// a line across the timeline, its words crossed by a band of light while it is at it.
    fn compaction_line<'a>(&'a self, t: Tokens, m: &'a Message, active: bool) -> El<'a> {
        let ink = t.muted_foreground;
        let words = text(polaris_core::compaction::label(m, active)).size(t.s(12.0)).line_height(4.0 / 3.0).wrapping(Wrapping::None);
        let words: El<'a> = if active {
            crate::anim::sweep(words, Band::Shine, ink, t.foreground).within(t.s(12.0) + 6.0, 0.0).still(self.settings().calm).into()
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
    fn thinking_row<'a>(&'a self, t: Tokens, thread: &'a Thread, toggle: Option<Msg>) -> El<'a> {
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
    fn step_row<'a>(&'a self, t: Tokens, thread: &'a Thread, idx: usize, alone: bool) -> El<'a> {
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
        let said = if alone { crate::timeline::lone_label(m) } else { crate::timeline::label(name, summary) };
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
    fn work_list<'a>(&'a self, t: Tokens, thread: &'a Thread, start: usize, items: &'a [Message]) -> El<'a> {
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
    fn thought<'a>(&'a self, t: Tokens, thread: &'a Thread, idx: usize, alone: bool) -> El<'a> {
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

    // ------------------------------------------------------------ one message

    /// `streaming`: the message is still arriving, so it has no footer yet.
    fn message<'a>(&'a self, t: Tokens, thread: &'a Thread, idx: usize, width: f32, streaming: bool) -> El<'a> {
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
                        let still = self.settings().calm || !self.streams.fresh(thread_id, idx);
                        let blocks = r.content.items().iter().enumerate().map(|(i, item)| {
                            let block = crate::anim::reveal(markdown::item(&viewer, settings, item, i), t.background, 0.0).rise(0.0).duration(crate::streamed::FADE).curve(crate::anim::ease_out_css);
                            block.still(still).id(key_of(&("block", thread_id, idx, i))).into()
                        });
                        column(blocks).spacing(settings.spacing).into()
                    }
                    None => prose(t, s.as_str()).size(t.s(BODY)).line_height(BODY_LINE).color(fade(t.foreground, 0.8)).source(Some(idx as u64)).into(),
                };
                let bot = match self.project(&thread.project_id) {
                    Some(p) => project_bot(t, &p.name, t.s(19.0), Mood::Idle, false),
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
                log_line(t, icon(tool_icon(name), t.s(16.0), ink), log_words(t, crate::timeline::label(name, summary), t.muted_foreground)).into()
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

    // ----------------------------------------------------------- the composer

    /// The composer (`ChatComposer.tsx`): the text, then model, reasoning and access at the left,
    /// attaching and sending at the right. `width` is the chat column's. `perch`: the pet stands
    /// on its edge.
    pub(crate) fn composer<'a>(&'a self, t: Tokens, thread: &'a Thread, project: Option<&'a Project>, running: bool, width: f32, perch: bool) -> El<'a> {
        let turn = running;
        let running = running || crate::shot::forced_running();
        let hint = fade(t.muted_foreground, 0.75);
        // The other of two threads has its own words and files here, and what is open over the
        // composer is not over this one.
        let here = self.has_focus(thread);
        let (typed, files, quotes) = (self.words_of(thread), self.files_of(thread), self.quotes_in(&thread.id));
        // Folded it is a single line, and its controls are in a strip under it (`feed.rs`).
        let folded = here && perch && self.is_folded(thread);
        // While a list is open over the composer (`mention.rs`), these keys are the list's.
        let (listing, rows) = (self.mention.is_some(), self.mention.as_ref().is_some_and(|m| !m.items.is_empty()));
        let stashed = self.stash_walks();
        // Build or Plan (`ComposerFooterModeControls`), where plan mode is offered.
        let plans = self.plan_offered(thread);
        // Enter alone may begin a new line. A thread that begins with Ctrl+Enter goes on beside
        // the next one.
        let (breaks, first) = (self.settings().send_key.breaks(typed.line_count()), self.unsent(thread));
        let picking = self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Model);
        // The up arrow in an empty composer brings back the thread's prompts, and the down arrow
        // walks forward again (`polaris_core::recall`). Not while the agent waits for an answer,
        // and not into a composer that holds a file, an image or a quote: the old prompt would
        // go out with the new context.
        // The keys of the user's keywords and of the project's actions are theirs: the text
        // takes nothing from them.
        let keyword_keys: Vec<polaris_core::keywords::Combo> = self.settings().keywords.iter().filter(|_| self.settings().keywords_on).filter_map(|k| k.shortcut.clone())
            .chain(self.project(&thread.project_id).into_iter().flat_map(|p| p.scripts.iter().filter_map(|s| s.shortcut.clone())))
            .collect();
        let walking = self.recall.is_some();
        let recalls = (walking || typed.is_empty())
            && files.is_empty()
            && quotes.is_empty()
            && self.queue_edit.is_none()
            && self.asks.get(&thread.id).is_none_or(|asks| asks.is_empty());
        // The two keys of the queue: steer with its first message, rewrite its last.
        let (steers, edits) = (self.steers_next(thread), self.edits_last(thread));
        let caret = typed.cursor();
        let caret = (caret.position.line, caret.position.column, caret.selection.is_some());
        let editor = text_editor(typed);
        let editor = if here { editor.id(crate::app::COMPOSER_ID) } else { editor }
            .font(uifont::current())
            .placeholder(if folded { String::new() } else { self.composer_hint(thread) })
            .on_action(Msg::Editor)
            .height(Length::Shrink)
            .min_height(t.s(if folded { 32.0 } else { 70.0 }))
            .max_height(t.s(if folded { 32.0 } else { 228.0 }))
            .size(t.s(BODY))
            .line_height(BODY_LINE)
            .padding(4)
            .key_binding(move |kp| {
                use crate::mention::MentionMsg;
                use iced::keyboard::{Key, key::Named};
                if listing && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    let list = |m: MentionMsg| Some(text_editor::Binding::Custom(Msg::Mention(m)));
                    match &kp.key {
                        Key::Named(Named::Escape) => return list(MentionMsg::Dismiss),
                        Key::Named(Named::ArrowDown) if rows => return list(MentionMsg::Nudge(1)),
                        Key::Named(Named::ArrowUp) if rows => return list(MentionMsg::Nudge(-1)),
                        Key::Named(Named::Enter) if rows => return list(MentionMsg::Take(None)),
                        Key::Named(Named::Tab) if rows && !kp.modifiers.shift() => return list(MentionMsg::Take(None)),
                        _ => {}
                    }
                }
                // The same for the open list of stashed prompts (`stash.rs`).
                if stashed && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    use crate::stash::StashMsg;
                    let list = |m: StashMsg| Some(text_editor::Binding::Custom(Msg::Stash(m)));
                    match &kp.key {
                        Key::Named(Named::ArrowDown) => return list(StashMsg::Nudge(1)),
                        Key::Named(Named::ArrowUp) => return list(StashMsg::Nudge(-1)),
                        Key::Named(Named::Enter) => return list(StashMsg::Take(None)),
                        Key::Named(Named::Backspace) if kp.modifiers.command() => return list(StashMsg::Drop(None)),
                        _ => {}
                    }
                }
                if let Key::Character(c) = &kp.key
                    && c.as_str().eq_ignore_ascii_case("v") && kp.modifiers.command() && !kp.modifiers.shift() && matches!(kp.status, text_editor::Status::Focused { .. })
                {
                    return Some(text_editor::Binding::Custom(Msg::Paste));
                }
                // A shortcut must not also type its character (Alt+1, say) or begin a new line: the
                // window's own listener does what it is for.
                if let Some(keys) = keys::combo(&kp.key, kp.modifiers, kp.text.as_deref())
                    && (keyword_keys.contains(&keys) || keys::action(&keys).is_some_and(|action| match action {
                        Action::SteerQueued => steers,
                        Action::RailUp | Action::RailDown => picking,
                        _ => true,
                    }))
                {
                    return None;
                }
                if recalls && kp.modifiers.is_empty() && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    use polaris_core::recall::Direction;
                    match &kp.key {
                        Key::Named(Named::ArrowUp) => return Some(text_editor::Binding::Custom(Msg::Recall(Direction::Back))),
                        Key::Named(Named::ArrowDown) if walking => return Some(text_editor::Binding::Custom(Msg::Recall(Direction::Forward))),
                        _ => {}
                    }
                }
                // From the start of the draft Alt+Up reaches the queue; from elsewhere in its first
                // line it goes to that start, so a second press does.
                if edits && kp.modifiers == iced::keyboard::Modifiers::ALT && matches!(kp.key, Key::Named(Named::ArrowUp)) && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    match caret {
                        (0, 0, false) => return Some(text_editor::Binding::Custom(Msg::Shortcut(Action::EditQueued))),
                        (0, ..) => return Some(text_editor::Binding::Move(text_editor::Motion::DocumentStart)),
                        _ => {}
                    }
                }
                // Shift+Tab goes from building to planning and back.
                if plans && matches!(kp.key, Key::Named(Named::Tab)) && kp.modifiers.shift() && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    return Some(text_editor::Binding::Custom(Msg::Plan(PlanMsg::ToggleMode)));
                }
                if matches!(kp.key, Key::Named(Named::Enter)) && !kp.modifiers.shift() && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    return Some(text_editor::Binding::Custom(on_enter(kp.modifiers.command(), breaks, first)));
                }
                if matches!(kp.key, Key::Named(Named::Enter)) && kp.modifiers.shift() && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    return Some(text_editor::Binding::Custom(Msg::NewLine));
                }
                text_editor::Binding::from_key_press(kp)
            })
            .style(move |_, _| text_editor::Style { background: Background::Color(Color::TRANSPARENT), border: Border::default(), placeholder: hint, value: t.foreground, selection: t.primary_subtle });
        let editor = crate::fields::editor(editor, &format!("composer:{}", thread.id), typed, Msg::Editor);

        let open = |kind: PopupKind| here && self.popup.as_ref().is_some_and(|p| p.kind == kind);
        // An agent's questions wait: the buttons for them are wider than Send, and the labels
        // at the left make room sooner.
        let asking = self.question_of(&thread.id).filter(|_| !self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread.id));
        // A plan waits for the user's word: "Refine" or "Implement" take the round button's place.
        let answer = if asking.is_some() { None } else { self.plan_answer(thread) };
        // The Build/Plan switch and those wider buttons take their room from the labels.
        let wider = match answer {
            Some(crate::send::PlanAnswer::Implement) => 106.0,
            Some(crate::send::PlanAnswer::Refine) => 42.0,
            None => 0.0,
        } + if plans { 51.0 } else { 0.0 }
            + if self.context_metered(thread) { 36.0 } else { 0.0 };
        let (effort_from, access_from) = if asking.is_some() { (860.0, 860.0) } else { (560.0 + wider, 660.0 + wider) };
        // A narrow column keeps the icons and drops labels from the right. A narrower one (two
        // threads side by side, say) drops the arrows and the lines between too, and what is left
        // is the model's name's: Send stays in view.
        let tight = width < 440.0 + wider;
        let (room, mark) = if folded { (Room::Small, 14.0) } else { (if tight { Room::Tight } else { Room::Full }, 16.0) };
        let model = control(t, crate::popups::model_mark_at(t, thread.provider, thread.model.as_deref(), mark), Some(self.settings().model_label(thread.provider, thread.model.as_deref())), open(PopupKind::Model), PopupKind::Model, "Model", keys::hint(Action::ModelPicker), if room == Room::Tight { Room::Full } else { room });
        let effort = control(t, icon("brain", t.s(mark), room.ink(t, open(PopupKind::Tune))).into(), (width >= effort_from).then(|| thread.reasoning_label()), open(PopupKind::Tune), PopupKind::Tune, "Reasoning", keys::hint(Action::Effort), room);
        let access = control(t, icon(crate::popups::access_icon_name(thread.access), t.s(mark), room.ink(t, open(PopupKind::Access))).into(), (width >= access_from).then(|| thread.access.label().to_owned()), open(PopupKind::Access), PopupKind::Access, "Access", keys::hint(Action::Access), room);
        let sep = || -> El<'a> {
            let (wide, high, apart) = match room {
                Room::Full => (1.0, 16.0, 6),
                Room::Tight => (0.0, 16.0, 0),
                Room::Small => (1.0, 14.0, 6),
            };
            container(container(space().width(wide).height(high)).style(move |_| surface(t.border, Color::TRANSPARENT, 0.0))).padding([0, apart]).into()
        };
        let mut left = vec![model, sep(), effort, sep(), access];
        if plans {
            // Its word is the first to go where room is short.
            left.extend([sep(), mode_switch(t, &thread.id, thread.plan_mode, width >= access_from + 15.0, room)]);
        }
        // Where the project runs: isolated or not, or on another machine.
        if let Some(p) = project.filter(|p| room == Room::Full || p.isolated || p.remote.is_some()) {
            left.push(sep());
            left.push(match p.remote.as_ref().map(|_| self.location(p)) {
                Some(at) => ui::tip(t, container(icon("link", t.s(mark), t.primary_text)).center(t.s(if folded { 24.0 } else { 28.0 })), format!("Runs on {at}"), None, Position::Top),
                None => if folded { IconBtn::new("shield").small() } else { IconBtn::new("shield") }
                    .ink(if p.isolated { t.primary_text } else { t.muted_foreground })
                    .active(p.isolated)
                    .on(Msg::Isolate(p.id.clone(), !p.isolated))
                    .el(t, if p.isolated { "Isolated: the agent only reaches this project. Click to turn off." } else { "Not isolated. Click to isolate this project." }, None, Position::Top),
            });
        }

        let ready = !typed.text().trim().is_empty() || !files.is_empty() || !quotes.is_empty();
        // `ComposerPrimaryActions.tsx`: send, steer the running turn with what is typed, or stop it.
        let editing = self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread.id);
        let queues = self.settings().follow_up == FollowUp::Queue;
        let what = crate::send::primary(crate::send::Scene { running, ready, editing, held: thread.queue_waits(), queues });
        let on = ready || what.always_on();
        // While a turn runs the button says both ways of sending (`submitTooltip`).
        let says = match crate::send::other(what) {
            _ if !on => String::new(),
            Some(_) => {
                let (this, that) = if queues { ("queue", "steer") } else { ("steer", "queue") };
                let key = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" };
                if breaks { format!("Click to {this}, {key}-click to {that}") } else { format!("Click to {this}, {key}-click or {key}+Enter to {that}") }
            }
            None => what.label().to_owned(),
        };
        let enter = match (breaks, cfg!(target_os = "macos")) {
            (false, _) => "Enter",
            (true, true) => "⌘+Enter",
            (true, false) => "Ctrl+Enter",
        };
        let send = ui::tip(t, crate::send::button(t, what, ready, self.settings().calm), says, (what != crate::send::Primary::Stop && crate::send::other(what).is_none()).then_some(enter), Position::Top);
        let mut right = Row::new().spacing(8).align_y(Alignment::Center);
        if self.settings().snapshots {
            right = right.push(IconBtn::new("camera").on(Msg::Snap(crate::snapshots::SnapMsg::Take(polaris_core::snapshot::Mode::Region))).el(t, "Take a snapshot", None, Position::Top));
        }
        if !tight || (asking.is_none() && answer.is_none()) {
            right = right.push(IconBtn::new("paperclip").on(Msg::PickAttachments).el(t, "Attach files", None, Position::Top));
        }
        right = right.extend(self.meters(t, thread));
        // An agent's questions wait (`pendingAction` in `ComposerPrimaryActions.tsx`): the
        // button goes on to the next question or hands the answers in, "Previous" goes back,
        // and the turn can still be stopped.
        match asking {
            Some((ask, q)) => {
                let (at, resting) = (q.draft.at(&ask.questions), self.is_answered(&thread.id, &ask.id));
                // In a narrow composer the buttons are the short ones (`compact`).
                let compact = width < polaris_core::questions::COMPACT_UNDER;
                // Words in the composer answer the question on show, or an option picked for it.
                let answered = !typed.text().trim().is_empty() || q.draft.can_advance(&ask.questions);
                if running {
                    right = right.push(ui::tip(t, crate::send::button(t, crate::send::Primary::Stop, false, self.settings().calm), crate::send::Primary::Stop.label(), None, Position::Top));
                }
                if at > 0 {
                    let back = (!resting).then_some(Msg::Question(QuestionMsg::Previous));
                    right = right.push(match compact {
                        true => ui::tip(t, ui::btn("").icon("chevron-left").on_maybe(back).el(t), "Previous question", None, Position::Top),
                        false => ui::btn("Previous").on_maybe(back).el(t),
                    });
                }
                let label = polaris_core::questions::action_label(at, q.draft.is_last(&ask.questions), resting, compact);
                right = right.push(answer_pill(t, label, (answered && !resting).then_some(Msg::Send), compact));
            }
            None => {
                right = right.push(match answer {
                    Some(crate::send::PlanAnswer::Refine) => pill(t, pill_words(t, "Refine"), Some(Msg::Send), if width < polaris_core::questions::COMPACT_UNDER { 12.0 } else { 16.0 }, 32.0, 999.0.into()),
                    Some(crate::send::PlanAnswer::Implement) => implement_split(t),
                    None => send,
                })
            }
        }
        let left = container(crate::fit::giving(left, 0, 0.0)).width(Length::Fill);

        let mut body = Column::new();
        if !files.is_empty() || !quotes.is_empty() {
            let quotes = quotes.iter().enumerate().map(|(i, q)| crate::citations::chip(t, q, Place::Composer(&thread.id, i, here && self.comment.as_ref().is_some_and(|c| c.is_on(i)))));
            let chips = row(quotes.chain(attachment_chips(t, files, true))).spacing(6).align_y(Alignment::Center).wrap();
            body = body.push(container(chips).padding(Padding { top: 16.0, left: 16.0, right: 16.0, bottom: 0.0 }));
        }
        // The text stands in the same place among the widgets either way: it keeps the focus. A
        // press on the folded one is not for the text, which moves while the composer unfolds. The
        // hint is cut to its one line, where the field's own would go on in another.
        let cover = folded.then(|| {
            let unfold = Msg::Feed(thread.id.clone(), crate::feed::Scrolled::Unfold);
            let line = typed.is_empty().then(|| fit(self.composer_hint(thread), t.s(BODY)).color(hint).line(t.s(BODY) * BODY_LINE));
            mouse_area(container(Column::new().push(line)).padding(4).width(Length::Fill).height(Length::Fill)).on_press(unfold).interaction(iced::mouse::Interaction::Text)
        });
        let field = container(stack![editor].push(cover)).width(Length::Fill);
        let mut under = None;
        if folded {
            let field = field.padding(Padding { top: 8.0, right: 8.0, bottom: 8.0, left: 12.0 });
            body = body.push(row![field, container(right).padding(Padding { right: 16.0, ..Padding::ZERO })].align_y(Alignment::Center));
            under = Some(strip_under(t, row![left], 8.0));
        } else {
            body = body.push(row![field.padding(Padding { top: 12.0, right: 12.0, bottom: 4.0, left: 12.0 })]);
            // The user's keywords, where they are turned on (`keywords.rs`).
            if let Some(strip) = self.keyword_strip(t, here) {
                body = body.push(container(strip).padding(Padding { top: 2.0, right: 16.0, bottom: 8.0, left: 16.0 }));
            }
            let controls = row![left, right].align_y(Alignment::Center).height(t.s(32.0));
            body = body.push(container(controls).padding(Padding { top: 0.0, right: 16.0, bottom: 16.0, left: 6.0 }));
        }
        let card_bg = Color { a: t.card.a * 0.8, ..t.card };
        let line = if t.dark { Color { a: 0.05, ..Color::WHITE } } else { t.border };
        let mut card: El<'a> = container(body)
            .padding(1)
            .style(move |_| container::Style {
                background: Some(Background::Color(card_bg)),
                border: Border { color: crate::theme::edge(card_bg, line), width: 1.0, radius: COMPOSER_RADIUS.into() },
                // `shadow-composer dark:shadow-none`: 0 12px 28px -18px at 40 %, which shows as a
                // soft shade under the lower edge and next to nothing at the sides.
                shadow: if t.dark { Shadow::default() } else { Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.16), offset: Vector::new(0.0, 8.0), blur_radius: 16.0 } },
                ..Default::default()
            })
            .into();
        if t.dark {
            card = stack![card, canvas(Sheen(Color { a: 0.031, ..Color::WHITE }, COMPOSER_RADIUS)).width(Length::Fill).height(Length::Fill)].into();
        }
        // The border's beam (`ComposerFx.tsx`): the running turn's reasoning level, a quieter
        // preview of it while a message is written, the low-usage flash, or the idle beam.
        let st = self.settings();
        let now = std::time::Instant::now();
        let flash = self.quota_low.flashing(now).filter(|_| here);
        let glow = crate::shot::forced_glow().or_else(|| {
            fx::pick(fx::Scene { calm: st.calm, beam: st.composer_beam, idle_beam: st.idle_beam, flashing: flash.is_some(), running, typing: ready, tier: fx::tier_for(Some(thread.level())) })
        });
        // A flash forced for a screenshot is shown at the moment the beams' clock is stopped at.
        let since = flash.unwrap_or_else(|| now.checked_sub(std::time::Duration::from_secs_f32(crate::shot::beam_at().unwrap_or(0.0))).unwrap_or(now));
        let look = glow.and_then(|g| fx::glow_look(g, t.dark, t.error, since));
        // Always mounted, so a beam fades in and out instead of popping.
        card = stack![card, crate::beam::beam(look, COMPOSER_RADIUS)].into();
        // The list a typed `@`, `/` or `$` opens stands on this card's top edge.
        card = crate::anim::probe(card, Msg::ComposerAt);

        let mut strips: Vec<El<'a>> = vec![];
        // What sits on the composer's top edge: the messages queued behind the running turn,
        // then what the agent waits for, or else its list of steps; then what it left running;
        // then the usage limit, or that the thread is put away.
        // What came of it while the user was gone stands over all of that.
        if let Some(gone) = self.gone_banner(t, thread) {
            strips.push(gone);
        }
        if let Some(setup) = self.setup_banner(t, thread) {
            strips.push(setup);
        }
        if let Some(queue) = self.queue_banner(t, thread, running) {
            strips.push(queue);
        }
        if let Some(approval) = self.approval_banner(t, thread) {
            strips.push(approval);
        } else if let Some(question) = self.question_banner(t, thread) {
            strips.push(question);
        } else if let Some(plan) = self.plan_banner(t, thread) {
            strips.push(plan);
        } else if let Some(tasks) = self.tasks_banner(t, thread, running, width) {
            strips.push(tasks);
        }
        if let Some(work) = self.work_banner(t, thread) {
            strips.push(work);
        }
        let limited = !running && self.out_of_usage(thread);
        if limited {
            strips.push(self.limit_bar(t, thread, width));
        }
        // One that is out of the way until its limit is reset says both.
        if let Some(banner) = self.put_away_banner(t, thread).filter(|_| !thread.messages.is_empty()).or_else(|| self.resume_banner(t, thread).filter(|_| !limited)) {
            strips.push(banner);
        }
        // Snow lies on whatever is topmost: the first strip, or else the composer itself.
        let bare = strips.is_empty();
        let strips = Column::with_children(strips.into_iter().enumerate().map(|(i, s)| crate::winter::frost(s, 16.0).inset(22.0).ice(0.8).snow(if i == 0 { 7.0 } else { 0.0 }).el()));
        // The prompts put aside have a tab of their own at the right end, beside the strips.
        let pet = perch && self.pet_perches();
        let (mut all, mut aside) = (Column::new(), 0.0);
        if self.stash_shown(&thread.id) {
            let tab = container(crate::winter::frost(self.stash_tab(t, pet && bare, here), 16.0).ice(0.8).el()).padding(Padding { right: 22.0, ..Padding::ZERO });
            // The strips end 22 px before their own right edge: the tab comes 4 px after them.
            all = all.push(row![strips.width(Length::Fill), tab].spacing(-18.0).align_y(Alignment::End));
            if !bare {
                aside = t.s(crate::stash::TAB) + 4.0;
            }
        } else if !bare {
            all = all.push(strips);
        }
        let snow = if bare { 9.0 } else { 0.0 };
        // It lies where it fell when the thread changes, but not on two composers at once.
        let snow_key = if self.split_shown() { key_of(&("composer", &thread.id)) } else { key_of(&"composer") };
        all = all.push(crate::winter::frost(card, COMPOSER_RADIUS).snow(snow).key(snow_key));
        all = all.push(under);
        // Under a new thread's composer: where it will work (`composer-context-strip`).
        if thread.messages.is_empty() && project.is_some_and(|p| !p.computer) {
            all = all.push(self.context_strip(t, thread, project));
        }
        if perch { self.perched(t, thread, turn, all.into(), aside) } else { all.into() }
    }

    /// The strip tucked under a new thread's composer (`composer-context-strip`): where it will
    /// work, and on which branch. Both open a menu.
    fn context_strip<'a>(&'a self, t: Tokens, thread: &'a Thread, project: Option<&'a Project>) -> El<'a> {
        let branch = project.and_then(|p| self.git.get(&p.id)).and_then(|g| g.branch.clone());
        let ink = fade(t.muted_foreground, 0.7);
        let chip = |ic: &'static str, label: String, kind: PopupKind| -> El<'a> {
            let open = self.popup.as_ref().is_some_and(|p| p.kind == kind);
            let line = row![icon(ic, t.s(12.0), ink), fit(label, t.s(12.0)).color(ink), icon("chevron-down", t.s(12.0), fade(t.muted_foreground, 0.5))].spacing(4).align_y(Alignment::Center);
            let face = quiet(container(line).center_y(t.s(24.0)).padding([0, 7]), Msg::OpenPopup(kind), t.accent, 8.0).selected(open, t.accent, None);
            crate::anim::probe(face, move |r| Msg::PillAt(kind, r))
        };
        let mut line = row![chip("folder", if thread.worktree.is_some() { "Worktree" } else { "Current checkout" }.into(), PopupKind::Checkout), space::horizontal()].align_y(Alignment::Center);
        if let Some(b) = branch {
            line = line.push(chip("git-branch", ellipsize(&b, 35), PopupKind::Branch));
        }
        strip_under(t, line, 4.0)
    }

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
    fn plan_banner<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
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
    fn tasks_banner<'a>(&'a self, t: Tokens, thread: &'a Thread, running: bool, width: f32) -> Option<El<'a>> {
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
    fn queue_banner<'a>(&'a self, t: Tokens, thread: &'a Thread, running: bool) -> Option<El<'a>> {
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
    fn approval_banner<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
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
    fn question_banner<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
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
    fn put_away_banner<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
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

/// The answers to a request for leave that stand in its menu, not as buttons of their own.
pub fn in_approval_menu(decision: polaris_core::provider::Decision) -> bool {
    use polaris_core::provider::Decision;
    !matches!(decision, Decision::Decline | Decision::Approve)
}

/// The mark before a step of the agent's list of steps (`ComposerTasksContent`).
fn task_mark(status: polaris_core::todo::Status) -> &'static str {
    use polaris_core::todo::Status;
    match status {
        Status::Completed => "check",
        Status::Running => "circle-dot",
        Status::Pending => "circle",
    }
}

/// What the end of a step's line says: how long the step took, or that it is worked on.
fn task_time(took_ms: Option<u64>, status: polaris_core::todo::Status) -> String {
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

/// One of the composer's worded buttons (`messageActionPillClassName`): the send button's
/// colour as a pill around `face`, `height` px high with `pad` px at each side.
fn pill<'a>(t: Tokens, face: El<'a>, msg: Option<Msg>, pad: f32, height: f32, radius: iced::border::Radius) -> El<'a> {
    let on = msg.is_some();
    let (base, hover) = crate::send::body(t, crate::send::Primary::Send);
    button(container(face).center_y(t.s(height)).padding([0.0, pad]))
        .padding(0)
        .on_press_maybe(msg)
        .style(move |_, status| {
            let fill = if matches!(status, button::Status::Hovered | button::Status::Pressed) { hover } else { base };
            // `disabled:opacity-64`
            let dim = if on { 1.0 } else { 0.64 };
            button::Style {
                background: Some(Background::Color(Color { a: fill.a * dim, ..fill })),
                text_color: Color { a: dim, ..t.primary_foreground },
                border: Border { radius, ..Default::default() },
                ..Default::default()
            }
        })
        .into()
}

/// What such a button says.
fn pill_words<'a>(t: Tokens, label: &'a str) -> El<'a> {
    text(label).size(t.s(14.0)).font(uifont::medium()).wrapping(Wrapping::None).into()
}

/// The composer's button while an agent's questions wait: what pressing it does, in words.
fn answer_pill<'a>(t: Tokens, label: &'a str, msg: Option<Msg>, compact: bool) -> El<'a> {
    pill(t, pill_words(t, label), msg, if compact { 12.0 } else { 16.0 }, 28.0, 999.0.into())
}

/// "Implement" and its arrow (`data-chat-composer-implement-actions`): the plan that waits is
/// carried out in this thread, or, from the arrow's menu, in a thread of its own.
fn implement_split<'a>(t: Tokens) -> El<'a> {
    let round = t.s(16.0);
    let here = pill(t, pill_words(t, "Implement"), Some(Msg::Send), 16.0, 32.0, iced::border::Radius { top_left: round, bottom_left: round, top_right: 0.0, bottom_right: 0.0 });
    let arrow = pill(t, icon("chevron-down", t.s(14.0), t.primary_foreground).into(), Some(Msg::OpenPopup(PopupKind::Implement)), 8.0, 32.0, iced::border::Radius { top_left: 0.0, bottom_left: 0.0, top_right: round, bottom_right: round });
    // `border-l border-message-action-foreground/20`
    let seam = crate::theme::mix_pub(crate::send::body(t, crate::send::Primary::Send).0, t.primary_foreground, 0.2);
    let seam = container(space().width(1).height(t.s(32.0))).style(move |_| surface(seam, Color::TRANSPARENT, 0.0));
    // The menu opens over the arrow and ends where it ends.
    let arrow = ui::tip(t, crate::anim::probe(arrow, |r| Msg::PillAt(PopupKind::Implement, r)), "Implementation actions", None, Position::Top);
    row![here, seam, arrow].align_y(Alignment::Center).into()
}

/// The composer's Build/Plan switch (`ComposerFooterModeControls`): a quiet button that stays
/// lit while the thread plans. `worded`: there is room for its word.
fn mode_switch<'a>(t: Tokens, thread_id: &str, plan: bool, worded: bool, room: Room) -> El<'a> {
    let ink = room.ink(t, plan);
    let Sizes { height, pad, gap, size } = room.sizes();
    let mark = size + 2.0;
    let mut line = row![if plan { icon("pencil-ruler", t.s(mark), ink) } else { icon("bot", t.s(mark + 2.0), ink) }].spacing(gap).align_y(Alignment::Center);
    if worded {
        line = line.push(text(if plan { "Plan" } else { "Build" }).size(t.s(size)).font(room.font()).color(ink).wrapping(Wrapping::None));
    }
    let face = quiet(container(line).center_y(t.s(height)).padding([0.0, pad]), Msg::Plan(PlanMsg::Mode(thread_id.to_owned(), !plan)), t.accent, 8.0).selected(plan, t.accent, None);
    ui::tip(t, face, if plan { "Plan mode — click to return to normal build mode" } else { "Default mode — click to enter plan mode" }, None, Position::Top)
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

/// What is tucked under the composer: its lower half shows (`composer-context-strip`).
fn strip_under<'a>(t: Tokens, line: Row<'a, Msg>, left: f32) -> El<'a> {
    let bg = if t.dark { Color { a: 0.018, ..Color::WHITE } } else { t.muted };
    let edge = if t.dark { Color { a: 0.07, ..Color::WHITE } } else { t.border };
    let strip = container(line).padding(Padding { top: 4.0, right: 8.0, bottom: 4.0, left }).width(Length::Fill).style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border { color: crate::theme::edge(t.background, edge), width: 1.0, radius: iced::border::bottom(16.0) },
        ..Default::default()
    });
    container(strip).padding([0, 22]).into()
}

/// The room that the composer's controls have (`size` in `ComposerControl.tsx`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Room {
    Full,
    /// Two threads side by side: no arrows, and no lines between.
    Tight,
    /// The strip under a folded composer.
    Small,
}

/// A control's height, its padding at the sides, the gaps in it, and the size of its words.
struct Sizes {
    height: f32,
    pad: f32,
    gap: f32,
    size: f32,
}

impl Room {
    fn sizes(self) -> Sizes {
        match self {
            Room::Full => Sizes { height: 28.0, pad: 10.0, gap: 6.0, size: 14.0 },
            Room::Tight => Sizes { height: 28.0, pad: 6.0, gap: 6.0, size: 14.0 },
            Room::Small => Sizes { height: 24.0, pad: 7.0, gap: 4.0, size: 12.0 },
        }
    }

    fn ink(self, t: Tokens, on: bool) -> Color {
        let ink = if on { t.foreground } else { t.muted_foreground };
        if self == Room::Small { fade(ink, if on { 0.8 } else { 0.7 }) } else { ink }
    }

    fn font(self) -> iced::Font {
        if self == Room::Small { uifont::current() } else { uifont::medium() }
    }
}

/// One of the composer's quiet buttons (`ComposerControl.tsx`): what it sets, its value, a chevron.
/// Opens `kind` above itself.
fn control<'a>(t: Tokens, lead: El<'a>, label: Option<String>, open: bool, kind: PopupKind, hint: &'a str, keys: Option<&'static str>, room: Room) -> El<'a> {
    let Sizes { height, pad, gap, size } = room.sizes();
    let mut line = vec![lead];
    line.extend(label.map(|label| fit(label, t.s(size)).font(room.font()).color(room.ink(t, open)).into()));
    let words = line.len() - 1;
    match room {
        Room::Full => line.push(icon("chevron-down", t.s(14.0), t.muted_foreground).into()),
        Room::Small => line.push(icon("chevron-down", t.s(12.0), fade(t.muted_foreground, 0.5)).into()),
        Room::Tight => {}
    }
    let face = quiet(container(crate::fit::giving(line, words, gap)).center_y(t.s(height)).padding([0.0, pad]), Msg::OpenPopup(kind), t.accent, 8.0).selected(open, t.accent, None);
    let face = iced::widget::mouse_area(face).on_right_press(Msg::OpenPopup(kind));
    // The pop-up opens above this very button.
    crate::anim::probe(ui::tip(t, face, if open { "" } else { hint }, keys, Position::Top), move |r| Msg::PillAt(kind, r))
}

/// The chips of a message's attachments, or of the composer's with a remove button on each. A
/// click on a picture shows it large, with the others of the same message beside it.
fn attachment_chips<'a>(t: Tokens, all: &'a [polaris_core::attachment::Attachment], composing: bool) -> impl Iterator<Item = El<'a>> {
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
fn attachment_chip<'a>(t: Tokens, a: &'a polaris_core::attachment::Attachment, remove: Option<usize>, open: Option<Msg>) -> El<'a> {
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
fn woke_line<'a>(t: Tokens, m: &'a Message) -> El<'a> {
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

/// At most `max` characters, with "…" when cut.
pub fn clip_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let cut: String = s.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}

/// Indexes of the thinking messages in the turn that holds `idx` (a turn runs from one prompt to
/// the next; a steer is part of its turn).
fn turn_thoughts(msgs: &[Message], idx: usize) -> Vec<usize> {
    let is_user = Message::starts_turn;
    let lo = msgs[..idx].iter().rposition(is_user).map_or(0, |p| p + 1);
    let hi = msgs[idx..].iter().position(is_user).map_or(msgs.len(), |p| idx + p);
    (lo..hi).filter(|&k| matches!(msgs[k], Message::Thinking { .. })).collect()
}

/// Whether the user message at `idx` failed: its turn ended in an error before any answer.
fn send_failed(msgs: &[Message], idx: usize) -> bool {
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

// ------------------------------------------------------------------- markdown

/// Markdown in the theme's colors, with the web's inline code chips (`.chat-markdown`).
pub fn md_style(t: Tokens) -> markdown::Style {
    let mut style = markdown::Style::from(&t.iced_theme());
    style.font = uifont::current();
    style.inline_code_font = uifont::code_font();
    style.code_block_font = uifont::code_font();
    style.inline_code_highlight.background = Background::Color(t.muted);
    style.inline_code_highlight.border = Border { color: t.border, width: 1.0, radius: 6.0.into() };
    style.inline_code_padding = Padding { top: 1.0, bottom: 1.0, left: 0.0, right: 0.0 };
    style.inline_code_color = t.foreground;
    style.link_color = t.primary_text;
    style
}

/// The sizes of a reply: 14 px text, headings from 20 px down, 10.4 px between blocks.
pub fn md_settings(t: Tokens) -> markdown::Settings {
    let px = |n: f32| iced::Pixels(t.s(n));
    markdown::Settings { text_size: px(BODY), h1_size: px(20.0), h2_size: px(18.0), h3_size: px(16.0), h4_size: px(14.0), h5_size: px(14.0), h6_size: px(14.0), code_size: px(13.0), spacing: iced::Pixels(10.4), style: md_style(t) }
}

/// Gives every inline code span (it has a highlight) a link that copies its text, at the web's
/// smaller size, in its own colour, with a no-break space at each side for the chip's padding (a
/// span's own padding only widens what is painted, over its neighbours).
///
/// A line of smaller letters would be a lower line: they get the height that the text's lines have
/// (`line`), and their chip the one it has in the browser, in the middle of that.
fn copyable_spans(spans: Vec<Span>, code_ink: Color, code_size: f32, line: f32) -> Vec<Span> {
    let around = (code_size * 1.3 + 5.2 - line) / 2.0;
    spans
        .into_iter()
        .map(|mut s| {
            if s.highlight.is_some() && s.link.is_none() {
                s.link = Some(format!("{COPY_LINK}{}", s.text));
                s.text = format!("\u{a0}{}\u{a0}", s.text).into();
                s.color = Some(code_ink);
                s.size = Some(iced::Pixels(code_size));
                s.line_height = Some(iced::widget::text::LineHeight::Absolute(line.into()));
                s.padding = Padding { top: around, bottom: around, ..s.padding };
            }
            s
        })
        .collect()
}

/// Bold runs in the app's own bold face (the default names a weight the font may not have).
fn weighted(spans: Vec<Span>) -> Vec<Span> {
    spans
        .into_iter()
        .map(|mut s| {
            if let Some(f) = s.font.filter(|f| f.weight == iced::font::Weight::Bold && s.highlight.is_none()) {
                s.font = Some(iced::Font { style: f.style, ..uifont::bold() });
            }
            s
        })
        .collect()
}

/// What the reader switched on single blocks of replies. A block is known by its text.
#[derive(Default)]
pub struct Blocks {
    /// Code whose lines do not wrap.
    pub unwrapped: std::collections::HashSet<u64>,
    /// Tables whose cells are cut to one line.
    pub collapsed: std::collections::HashSet<u64>,
    /// The diagrams, and which of them show their code.
    pub diagrams: crate::diagrams::Diagrams,
}

/// What tells one block of a reply from the others: its text.
pub(crate) fn block_key(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// A reply's Markdown, parsed once: iced's items, and its tables read again for our own layout.
#[derive(Debug)]
pub struct Reply {
    pub content: markdown::Content,
    pub tables: Vec<crate::mdtable::Table>,
    /// What tells the files of one name that it names apart.
    pub apart: Apart,
}

impl Reply {
    pub fn parse(text: &str) -> Self {
        let text = crate::html::read(text);
        let mut reply = Self { content: markdown::Content::parse(&text), tables: crate::mdtable::tables(&text, Vec::new()), apart: Apart::new() };
        reply.tell_apart();
        reply
    }

    /// More of the reply arrived: `chunk`, which made it `whole`.
    pub fn push_str(&mut self, chunk: &str, whole: &str) {
        // What a tag is depends on all that is around it.
        if let std::borrow::Cow::Owned(_) = crate::html::read(whole) {
            *self = Self::parse(whole);
            return;
        }
        self.content.push_str(chunk);
        self.tables = crate::mdtable::tables(whole, std::mem::take(&mut self.tables));
        // The end of a piece of code, or of a link.
        if chunk.contains(['`', ')']) {
            self.tell_apart();
        }
    }

    fn tell_apart(&mut self) {
        let cells = self.tables.iter().flat_map(|table| table.head.iter().chain(table.rows.iter().flatten()));
        self.apart = crate::named::apart(&self.content, cells);
    }
}

/// A proposed plan's Markdown, parsed once: all of it, and its first lines for the card of a
/// long one while that is folded.
pub struct PlanMd {
    pub full: Reply,
    pub preview: Option<Reply>,
}

impl PlanMd {
    pub fn parse(plan: &Plan) -> Self {
        use polaris_core::plan::{PREVIEW_LINES, displayed, folds, preview};
        Self { full: Reply::parse(&displayed(&plan.markdown)), preview: folds(&plan.markdown).then(|| Reply::parse(&preview(&plan.markdown, PREVIEW_LINES))) }
    }
}

/// `a`, `b` … `z`, `aa`: the marks of a numbered list inside another.
fn alpha(mut n: u64) -> String {
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(b'a' + (n % 26) as u8);
        n /= 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// `i`, `ii`, `iii`, `iv`: the marks of a numbered list two deep.
fn roman(mut n: u64) -> String {
    const PARTS: [(u64, &str); 13] = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
    if n == 0 || n >= 4000 {
        return n.to_string();
    }
    let mut out = String::new();
    for (value, mark) in PARTS {
        while n >= value {
            out.push_str(mark);
            n -= value;
        }
    }
    out
}

/// The mark of a bullet: a disc, a ring one list deeper, a square below that (the web's `ul`).
fn dot<'a>(t: Tokens, depth: usize) -> El<'a> {
    let ink = fade(t.foreground, 0.8);
    let side = t.s(5.0);
    let mark = container(space().width(side).height(side)).style(move |_| match depth {
        0 => surface(ink, Color::TRANSPARENT, side / 2.0),
        1 => surface(Color::TRANSPARENT, ink, side / 2.0),
        _ => surface(ink, Color::TRANSPARENT, 0.0),
    });
    container(mark).padding(Padding { left: t.s(8.0), ..Padding::ZERO }).into()
}

/// A task's checkbox, where its bullet would be.
fn tick<'a>(t: Tokens, done: bool) -> El<'a> {
    let side = t.s(13.0);
    if done {
        container(icon("check", t.s(10.0), t.primary_foreground)).center(side).style(move |_| surface(t.primary, Color::TRANSPARENT, 3.0)).into()
    } else {
        container(space()).width(side).height(side).style(move |_| surface(Color::TRANSPARENT, t.input, 3.0)).into()
    }
}

/// Markdown in replies as the web draws it: links open, inline code and code blocks copy.
pub(crate) struct CopyViewer<'b> {
    pub t: Tokens,
    pub copied: Option<&'b str>,
    /// The switches of single blocks. Without them code wraps, cells are whole, diagrams are code,
    /// and none has a switch.
    blocks: Option<&'b Blocks>,
    /// More of the text is still to come: its diagrams wait until it is whole.
    writing: bool,
    /// A click runs a command that stands by itself in a block of code.
    runs: bool,
    /// The reply's tables, and how many of them are drawn.
    tables: &'b [crate::mdtable::Table],
    drawn: Cell<usize>,
    /// The reply's width, and how much of it the lists and quotes around the block being drawn take.
    width: f32,
    indent: Cell<f32>,
    /// How deep in bulleted and in numbered lists the block being drawn is.
    depth: Cell<(usize, usize)>,
    /// The text being drawn is a table's cell: (semibold, wrapping, the first of its row).
    cell: Cell<Option<(bool, bool, bool)>>,
    /// The text being drawn is a quote's.
    quoted: Cell<bool>,
    /// The reply the text is part of (its place in the thread), for citing a selection.
    source: Option<u64>,
    /// The folder that the text names files from, if they are on this computer.
    folder: Option<std::path::PathBuf>,
    apart: Option<&'b Apart>,
}

impl<'b> CopyViewer<'b> {
    pub(crate) fn new(t: Tokens, copied: Option<&'b str>) -> Self {
        Self { t, copied, blocks: None, writing: false, runs: false, tables: &[], drawn: Cell::new(0), width: LANE - 8.0, indent: Cell::new(0.0), depth: Cell::new((0, 0)), cell: Cell::new(None), quoted: Cell::new(false), source: None, folder: None, apart: None }
    }

    /// For a reply in the chat: its blocks can be switched, its tables are laid out to `width`.
    pub(crate) fn reply(self, blocks: &'b Blocks, reply: &'b Reply, width: f32, at: usize) -> Self {
        Self { source: Some(at as u64), ..self.card(blocks, reply, width) }
    }

    /// For Markdown in a card of the chat (a proposed plan): drawn as a reply's, but part of
    /// none, so a selection of it is not cited.
    pub(crate) fn card(mut self, blocks: &'b Blocks, md: &'b Reply, width: f32) -> Self {
        self.blocks = Some(blocks);
        self.tables = &md.tables;
        self.apart = Some(&md.apart);
        self.width = width;
        self
    }

    pub(crate) fn writing(mut self, writing: bool) -> Self {
        self.writing = writing;
        self
    }

    /// Its commands can be run in a terminal under the chat.
    pub(crate) fn runs(mut self, runs: bool) -> Self {
        self.runs = runs;
        self
    }

    /// The text names files from this folder on.
    pub(crate) fn within(mut self, folder: Option<std::path::PathBuf>) -> Self {
        self.folder = folder;
        self
    }

    /// The files that a text names, and its links to the web, as chips. `at`: its size, and the
    /// height of its lines.
    fn named(&self, spans: Vec<Span>, at: (f32, f32)) -> (Vec<Span>, Vec<crate::chips::Chip<'static, Msg>>) {
        let spans = crate::web_links::found(crate::html::broken(spans), self.t.primary_text);
        crate::named::chips(self.t, at, spans, self.folder.as_deref().zip(self.apart))
    }

    /// Body text at 80 %; inline `code` copies itself when clicked (just that text). In a table
    /// it is a cell: semibold in the header, on one line where cells are cut.
    fn words<'a>(&self, settings: markdown::Settings, spans: Vec<Span>) -> El<'a>
    where
        'b: 'a,
    {
        let size = settings.text_size.0;
        let line = size * BODY_LINE;
        let (spans, chips) = self.named(spans, (size, line));
        let mut spans = weighted(copyable_spans(spans, self.t.foreground, self.t.s(12.0), line));
        let cell = self.cell.get();
        let (strong, wraps, _) = cell.unwrap_or((false, true, true));
        if strong {
            for (_, s) in spans.iter_mut().enumerate().filter(|(k, s)| s.highlight.is_none() && !chips.iter().any(|chip| chip.spans.start == *k)) {
                s.font = Some(uifont::semibold());
            }
        }
        // Copied, a cell follows the one before it in its row, and a list's item the line above.
        let sep = match cell {
            Some((_, _, false)) => Sep::Cell,
            Some(_) => Sep::Line,
            None if self.depth.get() != (0, 0) => Sep::Line,
            None => Sep::Block,
        };
        crate::select::rich(spans, mark(self.t))
            .size(size)
            .line_height(BODY_LINE)
            .color(if self.quoted.get() { self.t.muted_foreground } else { fade(self.t.foreground, 0.8) })
            .wrapping(if wraps { Wrapping::WordOrGlyph } else { Wrapping::None })
            .sep(sep)
            .beside(cell.is_some())
            .source(self.source)
            .on_link_click(<Self as markdown::Viewer<'a, Msg>>::on_link_click)
            .chips(chips)
            .into()
    }

    /// The items of a list, each behind its mark in a gutter (`mark` gets the item's place, and
    /// whether it is a task that is done).
    fn list<'a>(&self, settings: markdown::Settings, gutter: f32, bullets: &'a [markdown::Bullet], mark: impl Fn(usize, Option<bool>) -> El<'a>) -> El<'a>
    where
        'b: 'a,
    {
        let line = settings.text_size.0 * BODY_LINE;
        self.indent.set(self.indent.get() + gutter);
        let mut list = Column::new();
        let mut loose = false;
        for (k, bullet) in bullets.iter().enumerate() {
            let (items, done) = match bullet {
                markdown::Bullet::Point { items } => (items, None),
                markdown::Bullet::Task { items, done } => (items, Some(*done)),
            };
            let lead = container(mark(k, done)).width(gutter).height(line).align_y(Alignment::Center);
            let item = row![lead, markdown::view_with(items, settings, self)];
            // 4 px between items; after one that ends in a block of its own, that block's margin.
            let gap = if k == 0 { 0.0 } else if loose { settings.spacing.0 } else { 4.0 };
            loose = items.len() > 1;
            list = list.push(container(item).padding(Padding { top: gap, ..Padding::ZERO }));
        }
        self.indent.set(self.indent.get() - gutter);
        list.into()
    }

    /// A table as iced lays it out: columns as wide as their content. For tables our own reading
    /// of the reply did not find.
    fn plain_table<'a>(&self, settings: markdown::Settings, columns: &'a [markdown::Column], rows: &'a [markdown::Row]) -> El<'a>
    where
        'b: 'a,
    {
        let t = self.t;
        let cells = markdown::Settings { text_size: iced::Pixels(t.s(12.0)), spacing: iced::Pixels(14.0), ..settings };
        // The table draws its lines in the theme's strong background: a theme of its own whose
        // strong background is our hairline.
        let line = crate::theme::edge(t.background, if t.dark { Color { a: 0.06, ..Color::WHITE } } else { t.border });
        let theme = iced::Theme::custom_with_fn(
            "Polaris table".to_string(),
            t.iced_theme().palette(),
            move |palette| {
                let mut all = iced::theme::palette::Extended::generate(palette);
                all.background.strong.color = line;
                all
            },
        );
        iced::widget::themer(Some(theme), markdown::table(self, cells, columns, rows)).into()
    }
}

/// Links with this prefix copy the rest instead of opening anything.
const COPY_LINK: &str = "polaris-copy:";

impl<'a, 'b: 'a> markdown::Viewer<'a, Msg> for CopyViewer<'b> {
    fn on_link_click(url: markdown::Uri) -> Msg {
        match url.strip_prefix(COPY_LINK) {
            Some(code) => Msg::CopyCode(code.to_owned()),
            None => Msg::LinkClicked(url),
        }
    }

    fn paragraph(&self, settings: markdown::Settings, text: &markdown::Text) -> El<'a> {
        self.words(settings, text.spans(settings.style).to_vec())
    }

    /// Headings are semibold, in the full text color, 20 px after what came before.
    fn heading(&self, settings: markdown::Settings, level: &'a markdown::HeadingLevel, text: &'a markdown::Text, index: usize) -> El<'a> {
        use markdown::HeadingLevel as H;
        let size = match level {
            H::H1 => settings.h1_size,
            H::H2 => settings.h2_size,
            H::H3 => settings.h3_size,
            H::H4 => settings.h4_size,
            H::H5 => settings.h5_size,
            H::H6 => settings.h6_size,
        };
        let ink = if matches!(level, H::H6) { self.t.muted_foreground } else { self.t.foreground };
        let (mut spans, chips) = self.named(text.spans(settings.style).to_vec(), (size.0, size.0 * 1.3));
        for (_, s) in spans.iter_mut().enumerate().filter(|(k, s)| s.highlight.is_none() && !chips.iter().any(|chip| chip.spans.start == *k)) {
            s.font = Some(uifont::semibold());
        }
        container(crate::select::rich(spans, mark(self.t)).size(size).line_height(1.3).color(ink).source(self.source).on_link_click(Self::on_link_click).chips(chips))
            .padding(Padding { top: if index > 0 { 9.6 } else { 0.0 }, ..Padding::ZERO })
            .into()
    }

    /// Pictures on this machine are shown; anything remote stays a link, so
    /// reading a reply never fetches from the network.
    fn image(&self, settings: markdown::Settings, url: &'a markdown::Uri, _title: &'a str, alt: &markdown::Text) -> El<'a> {
        let (mut words, mut name) = crate::html::before_picture(alt.spans(settings.style).to_vec());
        let Some(picture) = crate::viewer::Picture::of_url(url, &crate::viewer::joined(&name), self.folder.as_deref()) else {
            if name.is_empty() {
                name.push(Span::new(url.clone()));
            }
            for span in name.iter_mut().filter(|span| span.link.is_none()) {
                span.link = Some(url.clone());
                span.color = Some(settings.style.link_color);
            }
            if !words.is_empty() {
                words.push(Span::new(" "));
            }
            words.extend(name);
            return self.words(settings, words);
        };
        let shown = container(iced::widget::image(iced::widget::image::Handle::from_path(&picture.path)).border_radius(10.0)).max_height(420).max_width(640);
        let shown = iced::widget::mouse_area(shown).on_press(Msg::Viewer(crate::viewer::ViewerMsg::OpenIn(picture, self.source))).interaction(iced::mouse::Interaction::ZoomIn);
        match words.is_empty() {
            true => shown.into(),
            false => column![self.words(settings, words), shown].spacing(settings.spacing).into(),
        }
    }

    /// A code block (`MarkdownCodeBlock`): its file or its language at the top left, line wrap and
    /// Copy at the top right, the code under them in the syntax theme's colors. A diagram is shown
    /// as such, until its code is asked for (`MarkdownMermaidCodeBlock`).
    fn code_block(&self, settings: markdown::Settings, language: Option<&'a str>, code: &'a str, _lines: &'a [markdown::Text]) -> El<'a> {
        let t = self.t;
        let source = code.trim_end_matches('\n');
        let key = block_key(source);
        let wraps = self.blocks.is_none_or(|b| !b.unwrapped.contains(&key));
        let (language, file) = crate::code::fence(language.unwrap_or_default());
        let mut tools = Row::new().spacing(2).align_y(Alignment::Center);
        if let Some(blocks) = self.blocks.filter(|_| !self.writing && language.eq_ignore_ascii_case("mermaid") && !source.trim().is_empty()) {
            if !blocks.diagrams.as_code(key) {
                return crate::diagrams::shown(t, &blocks.diagrams, source, self.copied, (self.width - self.indent.get()).max(1.0));
            }
            tools = tools.push(mini(t, "workflow", "Show diagram", t.muted_foreground, Msg::Diagram(crate::diagrams::DiagramMsg::Switch(key))));
        }
        if self.blocks.is_some() {
            tools = tools.push(press_mini(t, "text-wrap", if wraps { "Disable line wrap" } else { "Wrap lines" }, wraps, Msg::ToggleWrap(key)));
        }
        if let Some(command) = polaris_core::terminal::command_in(language, code).filter(|_| self.runs && !self.writing) {
            tools = tools.push(mini(t, "play", "Run in terminal", t.muted_foreground, Msg::Term(crate::terminals::TermMsg::Run(command.to_owned()))));
        }
        tools = tools.push(copy_mini(t, source, self.copied, "Copy code"));
        // A language with an icon of its own is told by that alone (`MarkdownCodeBlockTitleContent`).
        let words = |words: &'a str| fit(words, t.s(11.0)).color(fade(t.foreground, 0.72)).font(uifont::code_font());
        let title: El<'a> = match (file, crate::file_icons::language_icon(t, language, t.s(14.0))) {
            (Some(file), _) => row![crate::file_icons::file_icon(t, file, t.s(14.0)), words(file)].spacing(6).align_y(Alignment::Center).into(),
            (None, Some(icon)) => ui::tip(t, icon, language, None, Position::Top),
            (None, None) => words(if language.is_empty() { "text" } else { language }).into(),
        };
        let head = row![container(title).width(Length::Fill), tools].spacing(8).align_y(Alignment::Center).height(t.s(24.0));
        let size = settings.code_size;
        let lines = crate::code::lines(language, source).into_iter().enumerate().map(|(k, line)| {
            let mut spans: Vec<iced::advanced::text::Span<'a, markdown::Uri>> = line.into_iter().map(|(run, kind)| iced::advanced::text::Span::new(run).color(crate::code::ink(kind, t.dark, t.foreground))).collect();
            if spans.is_empty() {
                // An empty line keeps its height.
                spans.push(iced::advanced::text::Span::new(" "));
            }
            let line: El<'a> = crate::select::rich(spans, mark(t))
                .font(uifont::code_font())
                .size(size)
                .line_height(17.9 / 13.0)
                .wrapping(if wraps { Wrapping::WordOrGlyph } else { Wrapping::None })
                .sep(if k == 0 { Sep::Block } else { Sep::Line })
                .source(self.source)
                .into();
            line
        });
        let pre = container(Column::with_children(lines)).padding(Padding { top: 12.8, right: 14.4, bottom: 12.8, left: 14.4 });
        let body: El<'a> = if wraps {
            pre.width(Length::Fill).into()
        } else {
            iced::widget::scrollable(pre).direction(iced::widget::scrollable::Direction::Horizontal(iced::widget::scrollable::Scrollbar::new().width(4).scroller_width(4))).into()
        };
        let bg = Color { a: if t.dark { 0.026 } else { 0.03 }, ..t.foreground };
        let edge = if t.dark { Color::TRANSPARENT } else { fade(t.border, 0.7) };
        let block = container(column![container(head).padding(Padding { top: 6.0, right: 6.0, bottom: 0.0, left: 12.0 }), body]).width(Length::Fill).style(move |_| surface(bg, edge, 10.0));
        crate::winter::frost(block, 10.0).snow(6.0).el()
    }

    /// A bulleted list (`.chat-markdown ul`): the mark in a 20 px gutter, 4 px between items.
    fn unordered_list(&self, settings: markdown::Settings, bullets: &'a [markdown::Bullet]) -> El<'a> {
        let t = self.t;
        let (bulleted, numbered) = self.depth.get();
        self.depth.set((bulleted + 1, numbered));
        let list = self.list(settings, t.s(20.0), bullets, |_, done| match done {
            Some(done) => tick(t, done),
            None => dot(t, bulleted),
        });
        self.depth.set((bulleted, numbered));
        list
    }

    /// A numbered list (`.chat-markdown ol`): numbers, then letters and roman numerals by depth.
    fn ordered_list(&self, settings: markdown::Settings, start: u64, bullets: &'a [markdown::Bullet]) -> El<'a> {
        let t = self.t;
        let size = settings.text_size.0;
        let (bulleted, numbered) = self.depth.get();
        let mark = move |n: u64| match numbered {
            0 => n.to_string(),
            1 => alpha(n),
            _ => roman(n),
        };
        // One character fits the usual gutter; more widen it to their count plus one, in digits.
        let widest = (0..bullets.len() as u64).map(|k| mark(start + k).chars().count()).max().unwrap_or(1);
        let gutter = if widest <= 1 { t.s(20.0) } else { (widest as f32 + 1.0) * size * 0.54 };
        self.depth.set((bulleted, numbered + 1));
        let list = self.list(settings, gutter, bullets, |k, _| text(format!("{}.", mark(start + k as u64))).size(size).line_height(BODY_LINE).color(fade(t.foreground, 0.8)).width(gutter - size * 0.27).align_x(Alignment::End).into());
        self.depth.set((bulleted, numbered));
        list
    }

    /// A quote: a 2 px line at its left, its words quieter. Or an alert, whose line has the color
    /// of its kind, with a title and words like any others.
    fn quote(&self, settings: markdown::Settings, contents: &'a [markdown::Item]) -> El<'a> {
        let t = self.t;
        let first = if let Some(markdown::Item::Paragraph(text)) = contents.first() { text.spans(settings.style).to_vec() } else { vec![] };
        let alert = crate::alerts::of(&first);
        let (line, gap) = alert.map_or((t.border, 12.8), |(alert, _)| (alert.inks(t).1, 12.0));
        let bar = container(space().width(2)).height(Length::Fill).style(move |_| surface(line, Color::TRANSPARENT, 0.0));
        let before = (self.indent.get(), self.quoted.get());
        self.indent.set(before.0 + 2.0 + gap);
        self.quoted.set(alert.is_none());
        let mut body = Column::new().spacing(settings.spacing.0);
        if let Some((alert, mark)) = alert {
            let ink = alert.inks(t).0;
            let title = crate::select::plain(alert.title(), self::mark(t)).size(settings.text_size).line_height(BODY_LINE).font(uifont::medium()).color(ink).source(self.source);
            body = body.push(row![icon(alert.icon(), t.s(14.0), ink), title].spacing(t.s(6.0)).align_y(Alignment::Center));
            if first.len() > mark {
                body = body.push(self.words(settings, first[mark..].to_vec()));
            }
        }
        // An alert's mark is in its first paragraph.
        let rest = contents.iter().enumerate().skip(usize::from(alert.is_some()));
        let body = body.extend(rest.map(|(i, c)| markdown::item(self, settings, c, i)));
        self.indent.set(before.0);
        self.quoted.set(before.1);
        row![bar, body].spacing(gap).height(Length::Shrink).into()
    }

    fn rule(&self, _settings: markdown::Settings) -> El<'a> {
        hairline(self.t.border)
    }

    /// A table (`MarkdownTable`): as wide as the reply, 12 px cells, a hairline under every row;
    /// under it the switch that cuts its cells to one line, and Copy.
    fn table(&self, settings: markdown::Settings, columns: &'a [markdown::Column], rows: &'a [markdown::Row]) -> El<'a> {
        let t = self.t;
        // Ours is the next one with these headers.
        let titles: Vec<String> = columns.iter().map(|c| crate::mdtable::plain(&c.header)).collect();
        let tables: &'b [crate::mdtable::Table] = self.tables;
        let from = self.drawn.get().min(tables.len());
        let Some(found) = tables[from..].iter().position(|x| x.titles == titles) else {
            return self.plain_table(settings, columns, rows);
        };
        self.drawn.set(from + found + 1);
        let table = &tables[from + found];
        let key = block_key(&table.source);
        let whole = self.blocks.is_none_or(|b| !b.collapsed.contains(&key));
        let cells = markdown::Settings { text_size: iced::Pixels(t.s(12.0)), spacing: iced::Pixels(4.0), ..settings };
        let side = |k: usize| match table.align.get(k) {
            Some(Align::Center) => Alignment::Center,
            Some(Align::Right) => Alignment::End,
            _ => Alignment::Start,
        };
        let mut all: Vec<El<'a>> = Vec::with_capacity((table.rows.len() + 1) * table.head.len());
        for (k, c) in table.head.iter().enumerate() {
            self.cell.set(Some((true, false, k == 0)));
            all.push(container(markdown::view_with(c.items(), cells, self)).padding(Padding { top: 8.8, bottom: 8.8, left: 12.0, right: 12.0 }).align_x(side(k)).clip(true).into());
        }
        for row in &table.rows {
            for (k, c) in row.iter().enumerate() {
                self.cell.set(Some((false, whole, k == 0)));
                all.push(container(markdown::view_with(c.items(), cells, self)).padding(Padding { top: 7.2, bottom: 7.2, left: 12.0, right: 12.0 }).align_x(side(k)).clip(true).into());
            }
        }
        self.cell.set(None);
        // A cell asks for 384 px at most; the header's are whole unless cells are cut.
        let cap = t.s(384.0);
        let sheet = crate::mdtable::grid(all, table.head.len(), (self.width - self.indent.get()).max(0.0), (if whole { f32::INFINITY } else { cap }, cap), fade(t.border, 0.6));
        let sheet = iced::widget::scrollable(sheet).direction(iced::widget::scrollable::Direction::Horizontal(iced::widget::scrollable::Scrollbar::new().width(4).scroller_width(4)));
        let mut foot = Row::new().align_y(Alignment::Center);
        if self.blocks.is_some() {
            foot = foot.push(press_mini(t, if whole { "minimize-2" } else { "maximize-2" }, if whole { "Collapse table cells" } else { "Expand table cells" }, whole, Msg::ToggleCells(key)));
        }
        foot = foot.push(space::horizontal()).push(copy_mini(t, &table.source.replace(crate::html::BREAK, "<br>"), self.copied, "Copy table"));
        column![sheet, foot].spacing(2).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_of_the_agents_list_has_its_mark_and_its_time() {
        use polaris_core::todo::Status::*;
        // A misspelt name would show as a dot.
        for name in ["list-todo", task_mark(Completed), task_mark(Running), task_mark(Pending)] {
            assert!(crate::icons::known(name), "no icon named {name}");
        }
        assert_eq!(task_time(Some(3_200), Completed), "3.2s");
        assert_eq!(task_time(None, Running), "now");
        assert_eq!(task_time(None, Pending), "");
        // Completed in the same moment it was written: no time to tell.
        assert_eq!(task_time(None, Completed), "");
    }

    fn tool(name: &str) -> Message {
        Message::Tool { id: String::new(), name: name.into(), summary: String::new(), output: None, is_error: false }
    }

    #[test]
    fn a_subagents_last_words_stand_without_marks() {
        let sub = |status: SubStatus, said: &str| -> Subagent {
            let steps = [Message::Assistant { text: said.into(), at: None }];
            serde_json::from_value(serde_json::json!({"id": "s", "title": "Read the tide log", "status": status, "doing": "Running ls *.log | grep '**'", "steps": steps})).unwrap()
        };
        let line = |status, said| sub_line(&sub(status, said));
        assert_eq!(line(SubStatus::Completed, "The water was highest at **12:00**, see `tide.log`.\n\nMore below.").as_deref(), Some("The water was highest at 12:00, see tide.log."));
        assert_eq!(line(SubStatus::Failed, "## What I _found_").as_deref(), Some("What I found"));
        assert_eq!(line(SubStatus::Completed, "- [One](https://example.com) of two").as_deref(), Some("One of two"));
        // Nothing to read in it: the row says how it ended instead.
        assert_eq!(line(SubStatus::Completed, "---"), None);
        assert_eq!(line(SubStatus::Running, "**So far**").as_deref(), Some("Running ls *.log | grep '**'"), "a command stays as it is");
    }

    /// The words a reply's paragraphs would draw.
    fn shown(reply: &Reply) -> String {
        let style = markdown::Style::from_palette(iced::Theme::Dark.palette());
        let mut said = Vec::new();
        for item in reply.content.items() {
            if let markdown::Item::Paragraph(text) = item {
                said.push(text.spans(style).iter().map(|s| s.text.as_ref()).collect::<String>());
            }
        }
        said.join("\n")
    }

    #[test]
    fn a_reply_shows_its_words_while_they_arrive() {
        let mut whole = String::new();
        let mut reply: Option<Reply> = None;
        for k in 1..=6 {
            let chunk = format!("step {k} ");
            whole.push_str(&chunk);
            match reply.as_mut() {
                Some(r) => r.push_str(&chunk, &whole),
                None => reply = Some(Reply::parse(&chunk)),
            }
            assert_eq!(shown(reply.as_ref().unwrap()).trim(), whole.trim(), "after chunk {k}");
        }
    }

    #[test]
    fn the_column_keeps_clear_of_the_details_card() {
        // The Electron window at 1366 px: a main area of 1104.
        assert_eq!(lane_frame(1104.0, true, LANE), (44.0, 736.0));
        assert_eq!(lane_frame(1104.0, false, LANE), (184.0, 736.0));
        // Wide enough for both: centered.
        assert_eq!(lane_frame(1500.0, true, LANE), (382.0, 736.0));
        // Beside the right panel at 1366 px the chat has 564: the column takes all but 20 px a side.
        assert_eq!(lane_frame(564.0, false, LANE), (20.0, 524.0));
        // Too narrow: the column gives way, never the 20 px at its left.
        assert_eq!(lane_frame(1000.0, true, LANE), (20.0, 656.0));
        assert_eq!(lane_frame(30.0, false, LANE).1, 0.0);
        // As wide as the settings let it be, up to the window's edges or the details card.
        let [wide, full] = [ChatWidth::Wide, ChatWidth::Full].map(ChatWidth::most);
        assert_eq!((ChatWidth::default().most(), lane_frame(1500.0, false, wide)), (LANE, (174.0, 1152.0)));
        assert_eq!((lane_frame(1500.0, false, full), lane_frame(1500.0, true, full)), ((20.0, 1460.0), (20.0, 1156.0)));
    }

    #[test]
    fn the_details_card_needs_a_readable_column_beside_it() {
        // 640 for the column, 20 + 32 around it, 280 + 12 for the card.
        assert!(details_fit(984.0));
        assert!(!details_fit(983.0));
        assert!(!details_fit(564.0), "beside the right panel in a 1366 px window it opens from its button");
    }

    #[test]
    fn durations_read_short() {
        assert_eq!([duration(0), duration(42), duration(192), duration(3840)], ["0s", "42s", "3m 12s", "1h 4m"]);
    }

    #[test]
    fn only_the_turns_latest_thought_leads() {
        let think = || Message::Thinking { text: "x".into() };
        let user = || Message::User { text: "go".into(), attachments: vec![], at: None, steer: false };
        let msgs = vec![user(), think(), tool("Bash"), think(), user(), think()];
        assert_eq!(turn_thoughts(&msgs, 1), vec![1, 3]);
        assert_eq!(turn_thoughts(&msgs, 3), vec![1, 3]);
        assert_eq!(turn_thoughts(&msgs, 5), vec![5]);
    }

    #[test]
    fn a_steer_is_part_of_the_turn_it_steered() {
        let user = || Message::User { text: "go".into(), attachments: vec![], at: None, steer: false };
        let steer = || Message::User { text: "no, the other file".into(), attachments: vec![], at: None, steer: true };
        let think = || Message::Thinking { text: "x".into() };
        // The thoughts before and after it are one turn's.
        let msgs = vec![user(), think(), steer(), think(), user(), think()];
        assert_eq!(turn_thoughts(&msgs, 1), vec![1, 3]);
        assert_eq!(turn_thoughts(&msgs, 5), vec![5]);
    }

    #[test]
    fn failed_sends_are_spotted() {
        let user = || Message::User { text: "go".into(), attachments: vec![], at: None, steer: false };
        let err = || Message::Error { text: "boom".into() };
        let reply = || Message::Assistant { text: "ok".into(), at: None };
        assert!(send_failed(&[user(), err()], 0));
        assert!(!send_failed(&[user(), reply(), err()], 0));
        assert!(!send_failed(&[user()], 0), "still running is not failed");
        assert!(!send_failed(&[user(), user(), err()], 0));
    }

    #[test]
    fn a_message_shows_the_time_of_day_it_was_sent() {
        // 5 December 2026, 17:50 UTC.
        let at = 20_792 * 86_400 + 17 * 3600 + 50 * 60;
        assert_eq!(clock(at, 0), "5:50 PM");
        // Which keys send is up to the settings; Ctrl+Enter begins a thread beside the next one.
        assert!(matches!([on_enter(false, false, true), on_enter(true, false, false), on_enter(true, false, true)], [Msg::Send, Msg::SendOther, Msg::SendAway]));
        assert!(matches!([on_enter(false, true, true), on_enter(true, true, false), on_enter(true, true, true)], [Msg::NewLine, Msg::Send, Msg::Send]));
        assert_eq!(clock(at, 3600), "6:50 PM");
        assert_eq!(clock(at, -18 * 3600), "11:50 PM", "the day before, west of Greenwich");
        assert_eq!([clock(20_792 * 86_400, 0), clock(20_792 * 86_400 + 12 * 3600 + 5 * 60, 0)], ["12:00 AM", "12:05 PM"]);
    }

    #[test]
    fn nested_numbered_lists_count_in_letters_and_numerals() {
        assert_eq!([alpha(1), alpha(26), alpha(27), alpha(52), alpha(53)], ["a", "z", "aa", "az", "ba"]);
        assert_eq!([roman(1), roman(4), roman(9), roman(14), roman(2026)], ["i", "iv", "ix", "xiv", "mmxxvi"]);
        assert_eq!(roman(0), "0");
    }

    #[test]
    fn a_reply_keeps_its_tables_as_it_arrives() {
        let mut reply = Reply::parse("| a | b |\n|---|---|\n");
        assert_eq!(reply.tables.len(), 1);
        assert!(reply.tables[0].rows.is_empty());
        let whole = "| a | b |\n|---|---|\n| 1 | 2 |\n";
        reply.push_str("| 1 | 2 |\n", whole);
        assert_eq!((reply.tables.len(), reply.tables[0].rows.len()), (1, 1));
        // A block is known by its text alone.
        assert_eq!(block_key("x"), block_key("x"));
        assert_ne!(block_key("x"), block_key("y"));
    }

    #[test]
    fn inline_code_copies_itself() {
        let mut code = iced::advanced::text::Span::<'static, markdown::Uri>::new("cargo test");
        code.highlight = Some(iced::advanced::text::Highlight { background: Background::Color(Color::BLACK), border: Border::default() });
        let plain = iced::advanced::text::Span::<'static, markdown::Uri>::new("run ");
        let out = copyable_spans(vec![plain, code], Color::WHITE, 12.0, 22.75);
        assert_eq!(out[0].link, None);
        assert_eq!(out[1].link.as_deref(), Some("polaris-copy:cargo test"), "the copy is the code alone");
        assert_eq!(out[1].text, "\u{a0}cargo test\u{a0}");
        assert_eq!(out[1].size, Some(iced::Pixels(12.0)));
        assert_eq!(out[1].line_height, Some(iced::widget::text::LineHeight::Absolute(22.75.into())), "its line is as high as the others");
        assert!(matches!(<CopyViewer as markdown::Viewer<'_, Msg>>::on_link_click(out[1].link.clone().unwrap()), Msg::CopyCode(c) if c == "cargo test"));
    }
}
