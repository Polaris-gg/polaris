//! The pet: the chosen mascot sitting on the composer's top edge, showing what the agent is doing
//! (thinking, reading, writing, done, out of usage), falling asleep when nothing happens and waking
//! when you type. Click the star to pet it; right-click for its menu. On a new thread it is the
//! hero above the question instead.

use crate::app::*;
use crate::bot::{Mood, Tone};
use crate::theme::Tokens;
use crate::uifont::text;
use crate::view::*;
use iced::widget::{column, container, row, space, stack};
use iced::{Alignment, Length, Padding};
use polaris_core::model::{Mascot, Message, Thread};

impl App {
    /// The mascot at `size` for a thread, in the state its turn is in.
    pub fn pet(&self, t: Tokens, thread: &Thread, running: bool, size: f32, key: u64) -> El<'_> {
        let calm = self.settings().calm;
        match self.settings().mascot {
            Mascot::Star => self.star_pet(Some(&thread.id), size, None),
            // His picture leaves room round him for hops and flies: a larger box looks the same size.
            Mascot::Frog => crate::frog_view::frog(self.frog_state(thread, running), size * 1.3, key, !calm, self.frog_gpu()),
            Mascot::Orbie => {
                let mood = if running { Mood::Working } else { Mood::Idle };
                crate::bot::Bot { shape: crate::bot::ORBIE_SHAPE, mood, tone: Tone::orbie(t.dark), live: !calm, seed: 0x0b1e, size }.into()
            }
        }
    }

    /// What the pet's word says: the running step, or that usage ran out.
    fn pet_word(&self, thread: &Thread, running: bool) -> Option<&'static str> {
        if running {
            let thinking = matches!(thread.messages.last(), Some(Message::Thinking { .. }));
            return Some(self.thread_orb(thread, thinking).1);
        }
        self.out_of_usage(thread).then_some("Out of usage")
    }

    /// The composer with the pet sitting on its top edge, at the right, its word beside it.
    /// The pet stands on the composer's top edge, at its right end.
    pub fn pet_perches(&self) -> bool {
        self.settings().mascot != Mascot::Star || self.star_visible()
    }

    /// The composer with the pet on its top edge, `aside` px further in than at its right end.
    pub fn perched<'a>(&'a self, t: Tokens, thread: &'a Thread, running: bool, composer: El<'a>, aside: f32) -> El<'a> {
        if !self.pet_perches() {
            return composer;
        }
        let size = t.s(54.0);
        // How far the pet's feet go down onto the composer's edge.
        let sink = t.s(14.0);
        let mut seat = row![].spacing(8).align_y(Alignment::Center);
        // The word keeps its seat when there is none: the pet after it would otherwise start over
        // (and jump) each time a turn starts or ends.
        seat = seat.push(match self.pet_word(thread, running) {
            Some(word) => crate::anim::shimmer(text(word).size(t.s(13.0)), t.muted_foreground),
            None => space().into(),
        });
        // It stands with the thread that has the focus; its place on the other one is kept.
        let here = self.has_focus(thread);
        seat = seat.push(if here { self.pet(t, thread, running, size, 2) } else { space().width(size).height(size).into() });
        // The chat puts all of this in its column: the pet keeps to the column's right end.
        let layer = container(seat).width(Length::Fill).align_right(Length::Fill).padding(Padding { right: t.s(26.0) + aside, ..Padding::ZERO });
        let lowered = column![space().height(size - sink), composer];
        // Its box is there without one too: a column leaves out what has no height, and the composer
        // would start over (and forget the button being pressed) when the focus comes or goes.
        let menu = if here && self.settings().mascot == Mascot::Star { self.star_menu(t) } else { space().into() };
        column![container(menu).width(Length::Fill).align_right(Length::Fill), stack![lowered, layer]].into()
    }

    /// The pet as the new-thread hero, larger, with its name under it for Frogurt.
    pub fn hero_pet<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let calm = self.settings().calm;
        match self.settings().mascot {
            _ if !self.has_focus(thread) => space().height(0).into(),
            Mascot::Star if !self.star_visible() => space().height(0).into(),
            Mascot::Star => column![self.star_pet(Some(&thread.id), t.s(120.0), None), self.star_menu(t)].spacing(6).align_x(Alignment::Center).into(),
            Mascot::Frog => crate::frog_view::framed(t, polaris_frog::State::Idle, t.s(150.0), 3, !calm, self.frog_gpu(), Some("Frogurt")),
            Mascot::Orbie => crate::bot::Bot { shape: crate::bot::ORBIE_SHAPE, mood: Mood::Idle, tone: Tone::orbie(t.dark), live: !calm, seed: 0x0b1e, size: t.s(96.0) }.into(),
        }
    }
}
