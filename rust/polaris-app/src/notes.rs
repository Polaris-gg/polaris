//! Toasts in the window's corner: what the app did, could not do or is at, and the news of other
//! threads (`polaris_core::notify`) with their sound and their call for attention. They are the
//! Electron app's, as its `ui/toast.tsx` draws them.

use crate::app::{App, Msg};
use crate::browser_tab::WebMsg;
use crate::fit::fit;
use crate::icons::{self, icon};
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, Wrapping};
use crate::view::{El, surface};
use iced::widget::{Column, button, column, container, mouse_area, opaque, row, stack};
use iced::{Alignment, Length, Padding, Shadow, Subscription, Task, Vector};
use polaris_core::notify::{self, News, Sound};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long a toast stays (the default of the Electron app's), and how often its age is looked at.
const STAYS: Duration = Duration::from_millis(5000);
const BEAT: Duration = Duration::from_millis(250);
/// How many show at once: the newest ones.
const SHOWN: usize = 3;
/// `max-w-90` of the toasts' corner.
const WIDTH: f32 = 360.0;
/// The corner's distance from the window's edges (`--toast-inset` at desktop widths).
const INSET: f32 = 32.0;
/// So much of an error's text is shown, some four lines; its button copies all of it.
const LONG: usize = 180;

/// How a word is meant, which is its icon (`TOAST_ICONS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Info,
    Warn,
    Error,
    /// Something is under way: it stays until a word on the same topic takes its place.
    Busy,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// News of a thread, which opens from it: the one in the sidebar.
    Thread { news: News, thread: String, title: String },
    /// A thread that was sent off beside the one on screen, and opens from it.
    Begun { thread: String },
    /// A word of the app, and more about it below.
    Word { tone: Tone, title: String, about: String },
    /// The picture of a web page that was taken, with what can be done with it.
    Shot { file: PathBuf },
    /// So was a video of one.
    Film { file: PathBuf },
}

#[derive(Clone, Debug)]
pub struct Note {
    pub id: u64,
    pub what: What,
    /// When it goes by itself. Nothing: only when it is put away or another takes its place.
    until: Option<Instant>,
    /// What it is about, where a later word on that takes its place.
    topic: &'static str,
}

#[derive(Clone, Debug)]
pub enum NoteMsg {
    Open(u64),
    Close(u64),
    Hover(u64, bool),
    Beat(Instant),
}

#[derive(Default)]
pub struct Notes {
    pub list: Vec<Note>,
    next: u64,
    hovered: Option<u64>,
    /// When their age was last looked at.
    beat: Option<Instant>,
    /// What each thread's agent waited for when it was last told.
    waits: HashMap<String, News>,
    /// What the user was reminded of and has not done yet.
    reminded: HashSet<&'static str>,
}

impl Notes {
    /// This thread's question is known: it was open before Polaris closed.
    pub fn asked_before(&mut self, thread_id: &str) {
        self.waits.insert(thread_id.to_owned(), News::Input);
    }

    /// A wait that is over is forgotten, so the next one is news again.
    pub fn forget_waits(&mut self, still: impl Fn(&str) -> bool) {
        self.waits.retain(|thread, _| still(thread));
    }

    /// One toast for a thread (its latest news), one for a topic, and none twice. `stays`: until
    /// it is put away, where there is nothing.
    fn put(&mut self, what: What, topic: &'static str, stays: Option<Duration>, now: Instant) -> u64 {
        if self.list.is_empty() {
            self.beat = None;
        }
        self.next += 1;
        self.list.retain(|n| match (&n.what, &what) {
            (What::Thread { thread: a, .. }, What::Thread { thread: b, .. }) => a != b,
            _ => n.what != what && (topic.is_empty() || n.topic != topic),
        });
        self.list.push(Note { id: self.next, what, until: stays.map(|d| now + d), topic });
        self.next
    }

    /// The user sent this thread off and went on to the next.
    pub fn begun(&mut self, thread: String) {
        self.put(What::Begun { thread }, "", Some(STAYS), Instant::now());
    }

    fn take(&mut self, id: u64) -> Option<Note> {
        if self.hovered == Some(id) {
            self.hovered = None;
        }
        let at = self.list.iter().position(|n| n.id == id)?;
        Some(self.list.remove(at))
    }

    /// The number of the latest toast, to ask for what came after it.
    pub fn latest(&self) -> u64 {
        self.next
    }

    /// What the last word said after toast `id` is about.
    pub fn title_after(&self, id: u64) -> Option<&str> {
        self.list.iter().rev().filter(|n| n.id > id).find_map(|n| if let What::Word { title, .. } = &n.what { Some(title.as_str()) } else { None })
    }

    /// Takes back the last word said after toast `id`, as one line.
    pub fn take_after(&mut self, id: u64) -> Option<String> {
        let last = self.list.iter().rev().find(|n| n.id > id && matches!(n.what, What::Word { .. }))?.id;
        match self.take(last)?.what {
            What::Word { title, about, .. } if about.is_empty() => Some(title),
            What::Word { title, about, .. } => Some(format!("{title}: {about}")),
            What::Thread { .. } | What::Begun { .. } | What::Shot { .. } | What::Film { .. } => None,
        }
    }

    /// Time has passed: what is due goes. `held`: the pointer is on one, or the window is not the
    /// one that is looked at. Meanwhile none of them gets any older.
    fn age(&mut self, now: Instant, held: bool) {
        let gone = self.beat.replace(now).map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        if held {
            self.list.iter_mut().filter_map(|n| n.until.as_mut()).for_each(|until| *until += gone);
        } else {
            self.list.retain(|n| n.until.is_none_or(|until| now < until));
        }
    }

    /// Looks at the toasts' age, while there is one that has any.
    pub fn beats(&self) -> Subscription<Msg> {
        if self.list.iter().any(|n| n.until.is_some()) { iced::time::every(BEAT).map(|now| Msg::Note(NoteMsg::Beat(now))) } else { Subscription::none() }
    }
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
    /// A word to the user: what it is in a few words, and more about it (or nothing).
    pub fn say(&mut self, tone: Tone, title: impl Into<String>, about: impl Into<String>) {
        self.say_on("", tone, title, about);
    }

    /// What could not be done, and why.
    pub fn failed(&mut self, what: impl Into<String>, why: impl std::fmt::Display) {
        self.say(Tone::Error, what, format!("{why:#}"));
    }

    /// The same about something with several words to come: each takes the place of the one before.
    pub fn say_on(&mut self, topic: &'static str, tone: Tone, title: impl Into<String>, about: impl Into<String>) {
        let what = What::Word { tone, title: title.into(), about: about.into() };
        self.notes.put(what, topic, (tone != Tone::Busy).then_some(STAYS), Instant::now());
    }

    /// A picture of a web page was taken.
    pub(crate) fn show_shot(&mut self, file: PathBuf) {
        self.notes.put(What::Shot { file }, "", Some(STAYS), Instant::now());
    }

    /// A web page was recorded.
    pub(crate) fn show_film(&mut self, file: PathBuf) {
        self.notes.put(What::Film { file }, "", Some(STAYS), Instant::now());
    }

    /// Something waits for the user. It is said once, and stays until it is put away or done
    /// ([`App::hush`]).
    pub fn remind(&mut self, topic: &'static str, title: impl Into<String>, about: impl Into<String>) {
        if self.notes.reminded.insert(topic) {
            self.notes.put(What::Word { tone: Tone::Info, title: title.into(), about: about.into() }, topic, None, Instant::now());
        }
    }

    /// Nothing more to say on it.
    pub fn hush(&mut self, topic: &'static str) {
        self.notes.reminded.remove(topic);
        self.notes.list.retain(|n| n.topic != topic);
    }

    /// An error that stays until it is put away.
    pub fn warn_for_good(&mut self, title: impl Into<String>, about: impl Into<String>) {
        self.notes.put(What::Word { tone: Tone::Error, title: title.into(), about: about.into() }, "", None, Instant::now());
    }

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
        let phones = self.link_notify(thread_id, news);
        let st = self.settings();
        let (mode, in_app) = (st.notification_mode, st.in_app_notifications);
        if mode.is_off() && !in_app {
            return phones;
        }
        // An agent added to a thread tells under that thread's name.
        let lead = self.store.state.lead_of(thread_id).to_owned();
        let Some(title) = self.thread(&lead).map(|t| t.title.clone()) else { return phones };
        let open = self.in_sight(&lead);
        let route = notify::route(mode, in_app, self.focused, open);
        if route.sound {
            play(news.sound());
        }
        if route.note {
            self.notes.put(What::Thread { news, thread: lead.clone(), title: title.clone() }, "", Some(STAYS), Instant::now());
        }
        if route.system {
            return Task::batch([phones, self.tell_outside(lead, news, title)]);
        }
        phones
    }

    pub fn note_update(&mut self, msg: NoteMsg) -> Task<Msg> {
        match msg {
            NoteMsg::Open(id) => {
                if let Some(Note { what: What::Thread { thread, .. } | What::Begun { thread }, .. }) = self.notes.take(id) {
                    return Task::done(Msg::SelectThread(thread));
                }
            }
            NoteMsg::Close(id) => drop(self.notes.take(id)),
            NoteMsg::Hover(id, true) => self.notes.hovered = Some(id),
            NoteMsg::Hover(id, false) if self.notes.hovered == Some(id) => self.notes.hovered = None,
            NoteMsg::Hover(..) => {}
            NoteMsg::Beat(now) => {
                let held = self.notes.hovered.is_some() || !self.focused;
                self.notes.age(now, held);
            }
        }
        Task::none()
    }

    /// The toasts, in the window's top right corner under the header, the newest first.
    pub fn notes_overlay<'a>(&'a self, t: Tokens) -> Option<El<'a>> {
        if self.notes.list.is_empty() {
            return None;
        }
        let cards = self.notes.list.iter().rev().take(SHOWN).map(|n| card(t, n, self.copied.as_deref()));
        let pile = Column::with_children(cards).spacing(t.s(10.0)).width(t.s(WIDTH));
        Some(container(pile).align_right(Length::Fill).align_top(Length::Fill).padding(Padding { top: crate::view::BAR + t.s(INSET), right: t.s(INSET), ..Padding::ZERO }).into())
    }
}

/// One toast (`ToastBodyContent`): what it is with its icon, more about it under that, what can be
/// done with it, and a round button on the corner that takes it away.
fn card<'a>(t: Tokens, n: &'a Note, copied: Option<&str>) -> El<'a> {
    let size = t.s(14.0);
    let line = t.s(20.0);
    let mark = |glyph: &str, ink: iced::Color| -> El<'a> { icon(glyph, t.s(16.0), ink).into() };
    let (glyph, title, about, act): (El<'a>, &'a str, Option<El<'a>>, Option<El<'a>>) = match &n.what {
        What::Thread { news, title, .. } => {
            let glyph = match news {
                News::Completed => mark("circle-check", t.success_text),
                News::Approval => mark("shield-question-mark", t.warning_text),
                News::Failed => mark("circle-alert", t.error_text),
                News::Input | News::Limited => mark("message-circle-question-mark", t.info_text),
            };
            let open = ui::btn("Open thread").small().primary().on(Msg::Note(NoteMsg::Open(n.id))).el(t);
            (glyph, news.title(), Some(fit(title.as_str(), size).color(t.muted_foreground).into()), Some(open))
        }
        What::Begun { .. } => {
            let open = ui::btn("Open").small().primary().on(Msg::Note(NoteMsg::Open(n.id))).el(t);
            (mark("circle-check", t.success_text), "Started in background", None, Some(open))
        }
        What::Word { tone, title, about } => {
            let glyph = match tone {
                Tone::Good => mark("circle-check", t.success_text),
                Tone::Info => mark("info", t.info_text),
                Tone::Warn => mark("triangle-alert", t.warning_text),
                Tone::Error => mark("circle-alert", t.error_text),
                Tone::Busy => icons::spinner("loader-circle", t.s(16.0), fade(t.foreground, 0.8), true),
            };
            let words = (!about.is_empty()).then(|| {
                let shown = if *tone == Tone::Error { crate::view::clip_chars(about, LONG) } else { about.clone() };
                uifont::text(shown).size(size).line_height(iced::Pixels(line)).color(t.muted_foreground).wrapping(Wrapping::WordOrGlyph).into()
            });
            let copy = (*tone == Tone::Error && !about.is_empty()).then(|| {
                let done = copied == Some(about.as_str());
                let (glyph, ink, hint) = if done { ("check", t.success_text, "Copied error") } else { ("copy", fade(t.muted_foreground, 0.8), "Copy error") };
                let face = button(container(icon(glyph, t.s(12.0), ink)).center(t.s(20.0))).padding(0).on_press(Msg::CopyText(about.clone())).style(|_, _| button::Style::default());
                ui::tip(t, face, hint, None, Position::Top)
            });
            (glyph, title.as_str(), words, copy)
        }
        What::Shot { file } => {
            let path = file.display().to_string();
            let copy = |label: &'static str, this: &str| if copied == Some(this) { "Copied!" } else { label };
            let image = copy("Copy image", &crate::browser_tab::shot_mark(file));
            let deeds = row![
                ui::btn("Add to chat").small().primary().on(Msg::AttachPaths(vec![file.clone()])).el(t),
                ui::btn(image).small().on(Msg::Web(WebMsg::CopyShot(file.clone()))).el(t),
                ui::btn(copy("Copy path", &path)).small().on(Msg::CopyText(path)).el(t),
                ui::btn(crate::file_menu::reveal_label()).small().on(Msg::Web(WebMsg::ShowShot(file.clone()))).el(t),
            ];
            let deeds = container(deeds.spacing(t.s(6.0)).wrap().vertical_spacing(t.s(6.0))).padding(Padding { top: t.s(6.0), ..Padding::ZERO });
            (mark("circle-check", t.success_text), "Screenshot saved", Some(deeds.into()), None)
        }
        What::Film { file } => {
            let path = file.display().to_string();
            let copy = if copied == Some(&path) { "Copied!" } else { "Copy path" };
            let deeds = row![
                ui::btn(crate::file_menu::reveal_label()).small().primary().on(Msg::Web(WebMsg::ShowShot(file.clone()))).el(t),
                ui::btn(copy).small().on(Msg::CopyText(path)).el(t),
            ];
            let deeds = container(deeds.spacing(t.s(6.0))).padding(Padding { top: t.s(6.0), ..Padding::ZERO });
            (mark("circle-check", t.success_text), "Recording saved", Some(deeds.into()), None)
        }
    };
    let head = row![
        container(glyph).center_y(line),
        uifont::text(title).size(size).line_height(iced::Pixels(line)).font(uifont::medium()).color(t.foreground).wrapping(Wrapping::WordOrGlyph),
    ]
    .spacing(t.s(8.0));
    // Room for the round button; more of it where nothing stands before that.
    let end = if act.is_some() { 24.0 } else { 40.0 };
    let words = column![head].push(about).spacing(t.s(2.0)).width(Length::Fill);
    let bg = crate::view::popup_bg(t);
    let body = container(row![words].push(act).spacing(t.s(6.0)).align_y(Alignment::Center))
        .padding(Padding { top: t.s(12.0), bottom: t.s(12.0), left: t.s(14.0), right: t.s(end) })
        .width(Length::Fill)
        .style(move |_| container::Style { shadow: Shadow { color: iced::Color { a: 0.25, ..iced::Color::BLACK }, offset: Vector::new(0.0, 12.0), blur_radius: 24.0 }, ..surface(bg, crate::theme::edge(bg, t.border), 8.0) });
    // The round button sits on the card's corner, half outside it.
    let orb = t.s(24.0);
    let x = button(container(icon("x", t.s(12.0), t.muted_foreground)).center(orb)).padding(0).on_press(Msg::Note(NoteMsg::Close(n.id))).style(|_, _| button::Style::default());
    let x = crate::anim::hover(x, t.popover, orb).base(fade(t.popover, 0.92), Some(fade(t.border, 0.6)), Shadow { color: iced::Color { a: 0.18, ..iced::Color::BLACK }, offset: Vector::new(0.0, 1.0), blur_radius: 2.0 });
    let lift = t.s(6.0);
    let whole = stack![container(body).padding(Padding { top: lift, right: lift, ..Padding::ZERO }), container(ui::tip(t, x, "Dismiss notification", None, Position::Left)).align_right(Length::Fill)];
    let held = mouse_area(opaque(whole)).on_enter(Msg::Note(NoteMsg::Hover(n.id, true))).on_exit(Msg::Note(NoteMsg::Hover(n.id, false)));
    crate::anim::reveal(held, iced::Color::TRANSPARENT, 8.0).rise(10.0).key(n.id).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(news: News, thread: &str, title: &str) -> What {
        What::Thread { news, thread: thread.into(), title: title.into() }
    }

    fn word(tone: Tone, title: &str, about: &str) -> What {
        What::Word { tone, title: title.into(), about: about.into() }
    }

    #[test]
    fn a_thread_has_one_note_and_a_wait_is_forgotten_when_it_is_over() {
        let now = Instant::now();
        let mut notes = Notes::default();
        let first = notes.put(news(News::Approval, "t1", "Fix the build"), "", Some(STAYS), now);
        notes.put(news(News::Completed, "t2", "Write the docs"), "", Some(STAYS), now);
        let again = notes.put(news(News::Completed, "t1", "Fix the build"), "", Some(STAYS), now);
        // The thread's older note went; the other thread's stays, in the order they came.
        assert_eq!(notes.list.iter().map(|n| n.what.clone()).collect::<Vec<_>>(), [news(News::Completed, "t2", "Write the docs"), news(News::Completed, "t1", "Fix the build")]);
        assert!(notes.take(first).is_none() && notes.take(again).is_some());
        notes.waits.insert("t1".into(), News::Approval);
        notes.waits.insert("t2".into(), News::Input);
        notes.forget_waits(|thread| thread == "t2");
        assert_eq!(notes.waits.keys().collect::<Vec<_>>(), ["t2"]);
    }

    #[test]
    fn a_later_word_on_a_topic_takes_the_place_of_the_one_before() {
        let now = Instant::now();
        let mut notes = Notes::default();
        notes.put(word(Tone::Busy, "Importing…", ""), "import", None, now);
        notes.put(word(Tone::Warn, "Path copied", ""), "", Some(STAYS), now);
        notes.put(word(Tone::Good, "Import finished", "2 projects"), "import", Some(STAYS), now);
        let titles = |notes: &Notes| notes.list.iter().map(|n| if let What::Word { title, .. } = &n.what { title.clone() } else { String::new() }).collect::<Vec<_>>();
        assert_eq!(titles(&notes), ["Path copied", "Import finished"]);
        // The same said again is one toast, the newest.
        notes.put(word(Tone::Warn, "Path copied", ""), "", Some(STAYS), now);
        assert_eq!(titles(&notes), ["Import finished", "Path copied"]);
        // Each picture has its own.
        for file in ["one.png", "two.png", "one.png"] {
            notes.put(What::Shot { file: file.into() }, "", Some(STAYS), now);
        }
        assert_eq!(notes.list[2..].iter().map(|n| n.what.clone()).collect::<Vec<_>>(), ["two.png", "one.png"].map(|file| What::Shot { file: file.into() }));
        assert_eq!(notes.take_after(0).as_deref(), Some("Path copied"), "which is no word that can be taken back");
    }

    #[test]
    fn a_word_goes_after_its_time_unless_it_is_looked_at() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut notes = Notes::default();
        notes.put(word(Tone::Error, "Could not add the font", "no such file"), "", Some(STAYS), start);
        notes.put(word(Tone::Busy, "Importing…", ""), "import", None, start);
        notes.age(at(250), false);
        // Two seconds under the pointer do not count.
        notes.age(at(1_250), true);
        notes.age(at(2_250), true);
        notes.age(at(6_900), false);
        assert_eq!(notes.list.len(), 2);
        notes.age(at(7_000), false);
        assert_eq!(notes.list.len(), 1, "what is under way stays");
        assert!(notes.list[0].until.is_none());
    }

    #[test]
    fn what_was_said_since_can_be_taken_back() {
        let now = Instant::now();
        let mut notes = Notes::default();
        notes.put(word(Tone::Error, "Old", ""), "", Some(STAYS), now);
        let before = notes.latest();
        assert_eq!(notes.take_after(before), None);
        notes.put(word(Tone::Error, "Could not reach it", "no route"), "", Some(STAYS), now);
        assert_eq!(notes.take_after(before).as_deref(), Some("Could not reach it: no route"));
        assert_eq!(notes.list.len(), 1);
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
