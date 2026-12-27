//! Telling of a thread's news (`polaris_core::notify`): the sound, the call for attention, and
//! the notes inside the window for what happens in other threads, which are the Electron app's
//! in-app notifications as its `ui/toast.tsx` draws them.

use crate::app::{App, Msg, Page};
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::ui::{self, fade};
use crate::view::{El, surface};
use iced::widget::{Column, button, container, mouse_area, opaque, row, stack};
use iced::{Alignment, Length, Padding, Shadow, Task, Vector};
use polaris_core::notify::{self, News, Sound};
use std::collections::HashMap;
use std::time::Duration;

/// How long a note stays (the default of the Electron app's toasts), and how long after the
/// pointer has left it.
const STAYS: Duration = Duration::from_millis(5000);
const LINGERS: Duration = Duration::from_millis(2500);
/// How many notes show at once: the newest ones.
const SHOWN: usize = 3;
/// `max-w-90` of the toasts' corner.
const WIDTH: f32 = 360.0;
/// The corner's distance from the window's edges (`--toast-inset` at desktop widths).
const INSET: f32 = 32.0;

/// A note in the window's corner: what happened, in which thread.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: u64,
    pub news: News,
    /// The thread that opens from it: the one in the sidebar.
    pub thread: String,
    pub title: String,
}

#[derive(Clone, Debug)]
pub enum NoteMsg {
    Open(u64),
    Close(u64),
    Expired(u64),
    Hover(u64, bool),
}

#[derive(Default)]
pub struct Notes {
    pub list: Vec<Note>,
    next: u64,
    hovered: Option<u64>,
    /// What each thread's agent waited for when it was last told.
    waits: HashMap<String, News>,
}

impl Notes {
    /// A wait that is over is forgotten, so the next one is news again.
    pub fn forget_waits(&mut self, still: impl Fn(&str) -> bool) {
        self.waits.retain(|thread, _| still(thread));
    }

    /// One note for a thread: its latest news.
    fn put(&mut self, news: News, thread: String, title: String) -> u64 {
        self.next += 1;
        self.list.retain(|n| n.thread != thread);
        self.list.push(Note { id: self.next, news, thread, title });
        self.next
    }

    fn take(&mut self, id: u64) -> Option<Note> {
        if self.hovered == Some(id) {
            self.hovered = None;
        }
        let at = self.list.iter().position(|n| n.id == id)?;
        Some(self.list.remove(at))
    }
}

fn expire(id: u64, after: Duration) -> Task<Msg> {
    Task::perform(tokio::time::sleep(after), move |_| Msg::Note(NoteMsg::Expired(id)))
}

/// Plays one of the two sounds, without waiting for it.
fn play(sound: Sound) {
    static COMPLETION: &[u8] = include_bytes!("../assets/sounds/completion.wav");
    static INPUT: &[u8] = include_bytes!("../assets/sounds/input.wav");
    let (name, wav) = match sound {
        Sound::Completion => ("completion", COMPLETION),
        Sound::Input => ("input", INPUT),
    };
    std::thread::spawn(move || polaris_core::platform::play_sound(name, wav));
}

impl App {
    /// What the thread's agent waits for now, told when it is new.
    pub fn waits_news(&mut self, thread_id: &str) -> Task<Msg> {
        use crate::sidebar::Status;
        let now = self.waits_for(thread_id).map(|s| if s == Status::Approval { News::Approval } else { News::Input });
        let prior = match now {
            Some(news) => self.notes.waits.insert(thread_id.to_owned(), news),
            None => self.notes.waits.remove(thread_id),
        };
        notify::waits_news(prior, now).map_or(Task::none(), |news| self.tell(thread_id, news))
    }

    /// Tells the user of a thread's news, the ways the settings ask for (`notify::route`).
    pub fn tell(&mut self, thread_id: &str, news: News) -> Task<Msg> {
        let st = self.settings();
        let (mode, in_app) = (st.notification_mode, st.in_app_notifications);
        if mode.is_off() && !in_app {
            return Task::none();
        }
        // An agent added to a thread tells under that thread's name.
        let lead = self.store.state.lead_of(thread_id).to_owned();
        let Some(title) = self.thread(&lead).map(|t| t.title.clone()) else { return Task::none() };
        let open = self.page == Page::Chat && self.active_lead() == Some(lead.as_str());
        let route = notify::route(mode, in_app, self.focused, open);
        if route.sound {
            play(news.sound());
        }
        let mut tasks = Vec::new();
        if route.note {
            tasks.push(expire(self.notes.put(news, lead, title), STAYS));
        }
        if route.system {
            // The taskbar's button flashes, the dock's icon jumps.
            tasks.push(iced::window::latest().and_then(|id| iced::window::request_user_attention(id, Some(iced::window::UserAttention::Informational))));
        }
        Task::batch(tasks)
    }

    pub fn note_update(&mut self, msg: NoteMsg) -> Task<Msg> {
        match msg {
            NoteMsg::Open(id) => {
                if let Some(note) = self.notes.take(id) {
                    return Task::done(Msg::SelectThread(note.thread));
                }
            }
            NoteMsg::Close(id) => drop(self.notes.take(id)),
            // A note under the pointer stays until the pointer has left it.
            NoteMsg::Expired(id) if self.notes.hovered != Some(id) => drop(self.notes.take(id)),
            NoteMsg::Expired(_) => {}
            NoteMsg::Hover(id, true) => self.notes.hovered = Some(id),
            NoteMsg::Hover(id, false) => {
                if self.notes.hovered == Some(id) {
                    self.notes.hovered = None;
                    return expire(id, LINGERS);
                }
            }
        }
        Task::none()
    }

    /// The notes, in the window's top right corner under the header, the newest first.
    pub fn notes_overlay<'a>(&'a self, t: Tokens) -> Option<El<'a>> {
        if self.notes.list.is_empty() {
            return None;
        }
        let cards = self.notes.list.iter().rev().take(SHOWN).map(|n| card(t, n));
        let pile = Column::with_children(cards).spacing(t.s(10.0)).width(t.s(WIDTH));
        Some(container(pile).align_right(Length::Fill).align_top(Length::Fill).padding(Padding { top: crate::view::BAR + t.s(INSET), right: t.s(INSET), ..Padding::ZERO }).into())
    }
}

/// One note (`ToastBodyContent`): the news with its icon, the thread's title under it, "Open
/// thread", and a round button on the corner that takes the note away.
fn card<'a>(t: Tokens, n: &'a Note) -> El<'a> {
    let (glyph, ink) = match n.news {
        News::Completed => ("circle-check", t.success_text),
        News::Approval => ("shield-question-mark", t.warning_text),
        News::Failed => ("circle-alert", t.error_text),
        News::Input | News::Limited => ("message-circle-question-mark", t.info_text),
    };
    let size = t.s(14.0);
    let line = t.s(20.0);
    let head = row![
        container(icon(glyph, t.s(16.0), ink)).center_y(line),
        crate::uifont::text(n.news.title()).size(size).line_height(iced::Pixels(line)).font(crate::uifont::medium()).color(t.foreground),
    ]
    .spacing(t.s(8.0));
    let words = iced::widget::column![head, fit(n.title.as_str(), size).color(t.muted_foreground)].spacing(t.s(2.0)).width(Length::Fill);
    let open = ui::btn("Open thread").small().primary().on(Msg::Note(NoteMsg::Open(n.id))).el(t);
    let bg = crate::view::popup_bg(t);
    let body = container(row![words, open].spacing(t.s(6.0)).align_y(Alignment::Center))
        .padding(Padding { top: t.s(12.0), bottom: t.s(12.0), left: t.s(14.0), right: t.s(24.0) })
        .width(Length::Fill)
        .style(move |_| container::Style { shadow: Shadow { color: iced::Color { a: 0.25, ..iced::Color::BLACK }, offset: Vector::new(0.0, 12.0), blur_radius: 24.0 }, ..surface(bg, crate::theme::edge(bg, t.border), 8.0) });
    // The round button sits on the card's corner, half outside it.
    let orb = t.s(24.0);
    let x = button(container(icon("x", t.s(12.0), t.muted_foreground)).center(orb)).padding(0).on_press(Msg::Note(NoteMsg::Close(n.id))).style(|_, _| button::Style::default());
    let x = crate::anim::hover(x, t.popover, orb).base(fade(t.popover, 0.92), Some(fade(t.border, 0.6)), Shadow { color: iced::Color { a: 0.18, ..iced::Color::BLACK }, offset: Vector::new(0.0, 1.0), blur_radius: 2.0 });
    let lift = t.s(6.0);
    let whole = stack![container(body).padding(Padding { top: lift, right: lift, ..Padding::ZERO }), container(ui::tip(t, x, "Dismiss notification", None, iced::widget::tooltip::Position::Left)).align_right(Length::Fill)];
    let held = mouse_area(opaque(whole)).on_enter(Msg::Note(NoteMsg::Hover(n.id, true))).on_exit(Msg::Note(NoteMsg::Hover(n.id, false)));
    crate::anim::reveal(held, iced::Color::TRANSPARENT, 8.0).rise(10.0).key(n.id).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_has_one_note_and_a_wait_is_forgotten_when_it_is_over() {
        let mut notes = Notes::default();
        let first = notes.put(News::Approval, "t1".into(), "Fix the build".into());
        notes.put(News::Completed, "t2".into(), "Write the docs".into());
        let again = notes.put(News::Completed, "t1".into(), "Fix the build".into());
        // The thread's older note went; the other thread's stays, in the order they came.
        assert_eq!(notes.list.iter().map(|n| (n.thread.as_str(), n.news)).collect::<Vec<_>>(), [("t2", News::Completed), ("t1", News::Completed)]);
        assert!(notes.take(first).is_none() && notes.take(again).is_some_and(|n| n.title == "Fix the build"));
        notes.waits.insert("t1".into(), News::Approval);
        notes.waits.insert("t2".into(), News::Input);
        notes.forget_waits(|thread| thread == "t2");
        assert_eq!(notes.waits.keys().collect::<Vec<_>>(), ["t2"]);
    }

    #[test]
    fn the_sounds_are_wave_files_a_system_plays_as_they_are() {
        for wav in [&include_bytes!("../assets/sounds/completion.wav")[..], &include_bytes!("../assets/sounds/input.wav")[..]] {
            // RIFF, the size of the rest, WAVE, then the format: PCM, two channels, 44.1 kHz, 16 bits.
            assert_eq!((&wav[..4], &wav[8..16]), (&b"RIFF"[..], &b"WAVEfmt "[..]));
            assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize, wav.len() - 8);
            assert_eq!((u16::from_le_bytes([wav[20], wav[21]]), u16::from_le_bytes([wav[22], wav[23]]), u32::from_le_bytes(wav[24..28].try_into().unwrap()), u16::from_le_bytes([wav[34], wav[35]])), (1, 2, 44_100, 16));
            assert_eq!(&wav[36..40], b"data");
        }
    }
}
