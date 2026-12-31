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
use crate::slides::Side;
use crate::split::SplitMsg;
use crate::terminals::TermMsg;
use crate::theme::Tokens;
use crate::thread_menu::{MenuMsg, MenuPage};
use crate::ui::{self, IconBtn, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::{Column, Row, button, canvas, container, markdown, mouse_area, row, space, stack, text_editor};
use iced::{Alignment, Background, Border, Color, Length, Padding, Shadow, Vector};
use polaris_core::model::*;
use polaris_core::unseen;
use std::cell::Cell;

mod banners;
mod composer;
mod pane;
mod prose;
mod talk;

pub use banners::*;
use composer::*;
pub use prose::*;
pub use talk::*;

/// The chat's column, which the messages and the composer share (the web's 46rem).
pub const LANE: f32 = 736.0;
/// The room the column keeps from the main area's edges, and the narrowest column the details
/// card stands beside (`ChatCanvas.tsx`).
const PAD: f32 = 20.0;
/// The thread details card: its width, its distance from the window's edge, and the room the
/// chat keeps from it.
pub const DETAILS: f32 = 280.0;
pub const DETAILS_GAP: f32 = 12.0;
const DETAILS_CLEARANCE: f32 = 32.0;
/// The Electron window keeps a 6 px strip at its right edge free for resizing: the main area ends
/// there. Ours ends 2 px before the edge (the window's border), so 4 px are left to leave out.
pub const EDGE: f32 = 4.0;
/// The body text of messages: 14 px on a 22.8 px line.
const BODY: f32 = 14.0;
const BODY_LINE: f32 = 22.8 / 14.0;

/// "42s", "3m 12s", "1h 4m": how long a turn took or has been running.
pub(crate) fn duration(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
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

/// The words of a line across the timeline.
fn small<'a>(t: Tokens, words: impl iced::widget::text::IntoFragment<'a>, ink: Color) -> iced::widget::Text<'a> {
    text(words).size(t.s(11.0)).line_height(1.5).color(ink)
}

/// Text in one style that the pointer can select, in the interface font.
pub(crate) fn prose<'a>(t: Tokens, content: impl Into<std::borrow::Cow<'a, str>>) -> crate::select::Rich<'a, std::convert::Infallible, Msg> {
    crate::select::plain(content, mark(t)).font(uifont::current())
}

impl App {
    // --------------------------------------------------------------- the pane

    // ------------------------------------------------------------- the header

    // --------------------------------------------------------- the new thread

    // ----------------------------------------------------------- the timeline

    // ------------------------------------------------------------ one message

    // ----------------------------------------------------------- the composer
}

/// At most `max` characters, with "…" when cut.
pub fn clip_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let cut: String = s.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}

// ------------------------------------------------------------------- markdown

#[cfg(test)]
mod tests;
