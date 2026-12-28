//! The composer's stash (`ComposerStashBadge.tsx`, `ComposerStashMenu.tsx`): Ctrl+S puts what is
//! written aside, with its quotes and files, and Ctrl+S in an empty composer brings it back, in
//! this thread or any other. A tab on the composer's top edge counts the prompts put aside and
//! opens their list. What is kept, and how: `polaris_core::stash`.

use crate::app::*;
use crate::chat::quiet;
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::ui::{self, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::{Column, container, mouse_area, row, space, stack, text_editor};
use iced::{Alignment, Background, Border, Color, Length, Padding, Task};
use polaris_core::stash::{self, Stashed};
use std::time::Duration;

/// How long the tab stands out after a prompt went into it.
const PULSE: Duration = Duration::from_millis(1200);
/// About how wide the tab is: the pet keeps clear of it when it stands on a strip beside it.
pub const TAB: f32 = 92.0;

#[derive(Clone, Debug)]
pub enum StashMsg {
    /// Ctrl+S.
    Key,
    /// The tab, or the list's header.
    Toggle,
    Close,
    /// The arrows: one row down or up, around the ends.
    Nudge(i32),
    /// The pointer moved over a row.
    Light(String),
    /// Enter (the lit row) or a click (that one).
    Take(Option<String>),
    /// The ✕ of a row, or Ctrl+Backspace on the lit one.
    Drop(Option<String>),
    /// The tab no longer stands out for this prompt.
    Settled(String),
}

/// The open list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StashMenu {
    lit: usize,
    /// Counts the steps of the arrow keys: each brings the lit row into sight.
    steps: u64,
}

impl StashMenu {
    fn step(&mut self, by: i32, len: usize) {
        if len > 0 {
            self.lit = (self.lit as i32 + by).rem_euclid(len as i32) as usize;
            self.steps += 1;
        }
    }
}

/// What Ctrl+S does.
#[derive(Debug, PartialEq, Eq)]
enum Does {
    Nothing,
    Put,
    /// The one prompt there is comes back without asking.
    TakeOnly,
    Menu,
}

/// `held`: the composer is not for a new prompt now, since it holds an answer to the agent or a
/// queued message. `leave`: the agent waits for leave, and the composer is out of use.
fn key_does(leave: bool, held: bool, empty: bool, stashed: usize) -> Does {
    match (leave, held, empty) {
        (true, ..) => Does::Nothing,
        (_, true, _) => Does::Menu,
        (_, _, false) => Does::Put,
        _ if stashed == 1 => Does::TakeOnly,
        _ => Does::Menu,
    }
}

impl App {
    /// The tab stands on the composer's edge: something is put aside, and the agent does not
    /// wait for leave there.
    pub fn stash_shown(&self, thread_id: &str) -> bool {
        !self.store.state.stash.is_empty() && self.approval_ask(thread_id).is_none()
    }

    /// Whether the open list has rows for the arrow keys and Enter.
    pub fn stash_walks(&self) -> bool {
        self.stash_menu.is_some() && !self.store.state.stash.is_empty()
    }

    pub fn stash_update(&mut self, msg: StashMsg) -> Task<Msg> {
        let count = self.store.state.stash.len();
        let lit = self.stash_menu.as_ref().and_then(|m| self.store.state.stash.get(m.lit)).map(|e| e.id.clone());
        match msg {
            StashMsg::Key => return self.stash_key(),
            StashMsg::Toggle => {
                if self.stash_menu.take().is_none() {
                    // One list at a time over the composer.
                    if self.mention.is_some() {
                        let _ = self.mention_update(crate::mention::MentionMsg::Dismiss);
                    }
                    self.stash_menu = Some(StashMenu::default());
                }
                // The list's keys come through the composer.
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            StashMsg::Close => self.stash_menu = None,
            StashMsg::Nudge(by) => {
                if let Some(m) = &mut self.stash_menu {
                    m.step(by, count);
                }
            }
            StashMsg::Light(id) => {
                let at = self.store.state.stash.iter().position(|e| e.id == id);
                if let (Some(m), Some(at)) = (&mut self.stash_menu, at) {
                    m.lit = at;
                }
            }
            StashMsg::Take(id) => {
                if let Some(id) = id.or(lit) {
                    return self.unstash(&id);
                }
            }
            StashMsg::Drop(id) => {
                if let Some(id) = id.or(lit)
                    && stash::take(&mut self.store.state.stash, &id).is_some()
                {
                    let left = self.store.state.stash.len();
                    self.stash_menu = self.stash_menu.take().filter(|_| left > 0).map(|m| StashMenu { lit: m.lit.min(left - 1), ..m });
                    self.persist();
                }
            }
            StashMsg::Settled(id) => {
                self.stash_pulse = self.stash_pulse.take().filter(|new| *new != id);
            }
        }
        Task::none()
    }

    fn stash_key(&mut self) -> Task<Msg> {
        if self.page != Page::Chat || self.modal_open() || self.popup_held() {
            return Task::none();
        }
        let Some(id) = self.active_thread.clone() else { return Task::none() };
        let held = self.question_of(&id).is_some() || self.queue_edit.as_ref().is_some_and(|e| e.thread_id == id);
        let entry = Stashed { id: polaris_core::model::new_id("stash"), at: polaris_core::model::now_secs(), text: self.editor.text().trim().to_owned(), quotes: self.quotes.clone(), attachments: self.attachments.clone() };
        match key_does(self.approval_ask(&id).is_some(), held, entry.is_empty(), self.store.state.stash.len()) {
            Does::Nothing => Task::none(),
            Does::Menu => self.stash_update(StashMsg::Toggle),
            Does::TakeOnly => {
                let only = self.store.state.stash[0].id.clone();
                self.unstash(&only)
            }
            Does::Put => self.stash_put(&id, entry),
        }
    }

    /// Puts the composer's contents aside. It is emptied only once they are saved.
    fn stash_put(&mut self, thread_id: &str, entry: Stashed) -> Task<Msg> {
        let id = entry.id.clone();
        let before = self.store.state.stash.clone();
        let dropped = stash::put(&mut self.store.state.stash, entry);
        let draft = self.store.thread_mut(thread_id).map(|t| std::mem::take(&mut t.draft)).unwrap_or_default();
        if let Err(e) = self.store.save() {
            self.store.state.stash = before;
            if let Some(t) = self.store.thread_mut(thread_id) {
                t.draft = draft;
            }
            self.failed("Could not stash this prompt", e);
            return Task::none();
        }
        self.editor = text_editor::Content::new();
        self.quotes.clear();
        self.attachments.clear();
        self.stash_menu = None;
        self.stash_pulse = Some(id.clone());
        if dropped.is_some() {
            self.say(crate::notes::Tone::Info, "Oldest stashed prompt discarded", format!("The stash holds {} prompts.", stash::MOST));
        }
        Task::perform(tokio::time::sleep(PULSE), move |_| Msg::Stash(StashMsg::Settled(id.clone())))
    }

    /// Brings a prompt back into the composer, after what is written there.
    fn unstash(&mut self, id: &str) -> Task<Msg> {
        self.stash_menu = None;
        let Some(thread_id) = self.active_thread.clone() else { return Task::none() };
        let Some(entry) = stash::take(&mut self.store.state.stash, id) else { return Task::none() };
        let (files, gone): (Vec<_>, Vec<_>) = entry.attachments.into_iter().partition(|a| a.path.is_file());
        if !gone.is_empty() {
            let names: Vec<&str> = gone.iter().map(|a| a.name.as_str()).collect();
            self.say(crate::notes::Tone::Warn, "Some attachments were not restored", format!("They are no longer there: {}.", names.join(", ")));
        }
        self.fill_composer(&thread_id, entry.quotes, files, &entry.text)
    }

    /// The tab at the right end of the composer's top edge. `feet`: the pet stands on it.
    pub fn stash_tab<'a>(&'a self, t: Tokens, feet: bool) -> El<'a> {
        let (size, muted) = (t.s(12.0), t.muted_foreground);
        let pulsing = self.stash_pulse.is_some();
        let ink = if pulsing || self.stash_menu.is_some() { t.foreground } else { muted };
        let count = text(self.store.state.stash.len().to_string()).size(size).font(uifont::medium()).color(if pulsing { t.primary } else { muted });
        let line = row![
            container(icon("bookmark", size, muted)).center_x(t.s(24.0)),
            text("Stash").size(size).color(ink).wrapping(Wrapping::None),
            container(count).center_x(t.s(24.0)),
            space().width(if feet { t.s(58.0) } else { 0.0 }),
        ]
        .spacing(4)
        .align_y(Alignment::Center);
        let face = quiet(container(line).center_y(t.s(24.0)), Msg::Stash(StashMsg::Toggle), Color::TRANSPARENT, 6.0);
        let bg = Color { a: t.card.a * 0.8, ..t.card };
        let edge = if t.dark { Color { a: 0.07, ..Color::WHITE } } else { t.border };
        container(face)
            .padding([5, 4])
            .style(move |_| container::Style {
                background: Some(Background::Color(bg)),
                border: Border { color: crate::theme::edge(t.background, edge), width: 1.0, radius: iced::border::top(16.0) },
                ..Default::default()
            })
            .into()
    }

    /// The list of prompts put aside, on the composer's top edge.
    pub fn stash_layer<'a>(&'a self, t: Tokens) -> Option<El<'a>> {
        let menu = self.stash_menu.as_ref()?;
        let entries = &self.store.state.stash;
        let (size, muted) = (t.s(12.0), t.muted_foreground);
        let slot = |name: &'static str| container(icon(name, size, muted)).center_x(t.s(24.0));
        let words = |w: String| text(w).size(size).color(muted).wrapping(Wrapping::None);
        let head = row![
            slot("bookmark"),
            words("Stash".into()).width(Length::Fill),
            container(words(entries.len().to_string()).font(uifont::medium())).center_x(t.s(24.0)),
            container(icon("chevron-down", t.s(14.0), muted)).center(t.s(24.0)),
        ]
        .spacing(4)
        .align_y(Alignment::Center);
        let head = quiet(container(head).center_y(t.s(24.0)).width(Length::Fill), Msg::Stash(StashMsg::Close), Color::TRANSPARENT, 6.0);
        let body: El<'a> = if entries.is_empty() {
            let keys = crate::keys::hint(crate::keys::Action::Stash).unwrap_or_default();
            let hint = format!("Nothing stashed yet. Press {keys} with a prompt in the composer to stash it.");
            container(text(hint).size(size).color(muted)).padding(Padding { top: 4.0, right: 8.0, bottom: 4.0, left: t.s(28.0) }).into()
        } else {
            let most = t.s(384.0).min(self.window.height * 0.4);
            let scrolls = entries.len() as f32 * t.s(27.0) > most;
            let rows = entries.iter().enumerate().map(|(i, e)| stash_row(t, e, i == menu.lit));
            let list = Column::with_children(rows).spacing(1).padding(Padding { right: if scrolls { 10.0 } else { 0.0 }, ..Padding::ZERO });
            container(crate::anim::smooth_scroll_fit_to(list, key_of(&"stash"), fade(muted, 0.5), (menu.steps, menu.lit))).max_height(most).into()
        };
        let drawer = self.composer_drawer(t, container(Column::new().push(head).push(body)).padding(4).into())?;
        // A click elsewhere puts it away, as with any menu.
        let around = mouse_area(space().width(Length::Fill).height(Length::Fill)).on_press(Msg::Stash(StashMsg::Close)).on_right_press(Msg::Stash(StashMsg::Close));
        Some(stack![around, drawer].into())
    }
}

/// How the prompt begins, what it holds, its age, and a button to drop it.
fn stash_row<'a>(t: Tokens, e: &'a Stashed, lit: bool) -> El<'a> {
    let (size, muted) = (t.s(12.0), t.muted_foreground);
    let mut line = row![
        container(icon("file-text", size, muted)).center_x(t.s(24.0)),
        fit(e.snippet(), size).color(if lit { t.foreground } else { fade(t.foreground, 0.8) }).width(Length::Fill),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    let (images, files): (Vec<_>, Vec<_>) = e.attachments.iter().partition(|a| a.is_image() && a.path.is_file());
    if !images.is_empty() {
        let side = t.s(16.0);
        // They lie half over each other (`-space-x-1.5`).
        let pile = images.iter().take(3).map(|a| iced::widget::image(iced::widget::image::Handle::from_path(&a.path)).width(side).height(side).content_fit(iced::ContentFit::Cover).border_radius(4.0).into());
        line = line.push(iced::widget::Row::with_children(pile).spacing(-6.0));
    }
    if !files.is_empty() {
        line = line.push(row![icon("file", size, muted), text(files.len().to_string()).size(size).color(muted)].spacing(4).align_y(Alignment::Center));
    }
    let id = || e.id.clone();
    let age = match ago(e.at).as_str() {
        "now" => "just now".to_owned(),
        age => format!("{age} ago"),
    };
    line = line.push(container(text(age).size(size).color(muted).wrapping(Wrapping::None)).padding(Padding { left: 4.0, ..Padding::ZERO }));
    line = line.push(ui::icon_btn_small(t, "x", "Delete stashed prompt", Msg::Stash(StashMsg::Drop(Some(id())))));
    let bg = if lit { t.accent } else { Color::TRANSPARENT };
    let face = container(line).center_y(t.s(26.0)).width(Length::Fill).style(move |_| container::Style { background: Some(Background::Color(bg)), border: Border { radius: 4.0.into(), ..Default::default() }, ..Default::default() });
    let over = Msg::Stash(StashMsg::Light(id()));
    // Only a pointer that moves lights a row: the list may open under a resting one.
    mouse_area(face).on_move(move |_| if lit { Msg::Nothing } else { over.clone() }).on_press(Msg::Stash(StashMsg::Take(Some(id())))).interaction(iced::mouse::Interaction::Pointer).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_puts_aside_or_brings_back() {
        assert_eq!(key_does(false, false, false, 0), Does::Put);
        assert_eq!(key_does(false, false, false, 1), Does::Put, "never mixes a stashed prompt into a written one");
        assert_eq!(key_does(false, false, true, 1), Does::TakeOnly);
        assert_eq!(key_does(false, false, true, 0), Does::Menu, "the list then says how to stash");
        assert_eq!(key_does(false, false, true, 3), Does::Menu);
        // An answer in the making stays where it is.
        assert_eq!(key_does(false, true, false, 1), Does::Menu);
        assert_eq!(key_does(true, true, false, 1), Does::Nothing);
    }

    #[test]
    fn the_arrows_go_around_the_ends() {
        let mut m = StashMenu::default();
        m.step(-1, 3);
        assert_eq!((m.lit, m.steps), (2, 1));
        m.step(1, 3);
        assert_eq!((m.lit, m.steps), (0, 2));
        m.step(1, 0);
        assert_eq!((m.lit, m.steps), (0, 2));
    }
}
