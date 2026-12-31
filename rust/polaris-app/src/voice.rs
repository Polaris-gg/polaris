//! Talking instead of typing (the Electron app's `polaris/voice`): the round button beside "Attach
//! files", what happens between a press on it and the words in the composer, and its rows in the
//! settings. Hearing and having it written down is `polaris_core::voice`; the light in the
//! composer meanwhile is `voice_glow.rs`.

use crate::app::*;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::view::*;
use crate::voice_glow::Sound;
use iced::widget::canvas::{self, Path};
use iced::widget::{container, mouse_area, row, space, stack};
use iced::{Alignment, Color, Point, Size, Subscription, Task};
use polaris_core::store::home_dir;
use polaris_core::voice::{Deaf, Dictation, Ear, Keys, is_slip, write_down};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A press held for so long is for talking, and letting go ends it. A shorter one turns it on, and
/// the next one off.
const HELD: Duration = Duration::from_millis(350);

/// Something in a message for the one who takes it.
pub type Once<T> = Arc<Mutex<Option<T>>>;

#[derive(Clone, Debug)]
pub enum VoiceMsg {
    /// The button in the composer of this thread went down.
    Press(String),
    /// The microphone listens, or does not.
    Opened(u64, Once<Result<Ear, Deaf>>),
    /// Escape: nothing of it is kept.
    Drop,
    /// What was said, or why nobody knows.
    Written(u64, Result<String, String>),
    /// Clide listens by itself, for another program or for this one.
    Clide(Dictation),
    // The settings.
    On(bool),
    By(Backend),
    Port(String),
    Server(String),
    Model(String),
    Language(String),
    Key(String),
    KeepKey,
    ForgetKey,
}

/// Who writes it down, as the settings call them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Clide,
    Server,
}

impl std::fmt::Display for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Backend::Clide => "Clide (macOS app)",
            Backend::Server => "OpenAI-compatible server",
        })
    }
}

#[derive(Default)]
enum At {
    #[default]
    Rest,
    /// The microphone is being turned on. `ended`: the button was let go of before it was.
    Opens { ended: bool },
    Listens(Ear),
    /// What was said is being written down.
    Writes,
}

/// What the app knows of it while it runs.
#[derive(Default)]
pub struct Talk {
    at: At,
    /// Each recording has a number: what comes too late is about an earlier one.
    n: u64,
    /// The thread whose composer it is for.
    thread: String,
    /// The button is down since then.
    held: Option<Instant>,
    /// Why the last one came to nothing, until the next one.
    trouble: Option<String>,
    keys: Keys,
    /// The key that is being typed into the settings.
    typed: String,
    /// What Clide does by itself, and how loud it is there.
    clide: Option<Dictation>,
    loud: Arc<AtomicU32>,
}

impl Talk {
    pub(crate) fn new() -> Talk {
        let dir = home_dir();
        polaris_core::voice::forget(&dir);
        Talk { keys: Keys::read(&dir), ..Talk::default() }
    }

    /// Somebody talks, and Escape throws it away.
    pub(crate) fn listens(&self) -> bool {
        matches!(self.at, At::Opens { ended: false } | At::Listens(_))
    }
}

/// Ends it where the window does not wait for the microphone.
fn away(ear: Ear) -> Task<Msg> {
    Task::perform(tokio::task::spawn_blocking(move || drop(ear)), |_| Msg::Nothing)
}

impl App {
    pub(crate) fn voice_update(&mut self, m: VoiceMsg) -> Task<Msg> {
        match m {
            VoiceMsg::Press(thread) => match self.talk.at {
                At::Rest => return self.listen(thread),
                At::Writes => {}
                _ => {
                    self.talk.held = None;
                    return self.write_voice();
                }
            },
            VoiceMsg::Opened(n, slot) => {
                let Some(ear) = slot.lock().ok().and_then(|mut slot| slot.take()) else { return Task::none() };
                let ended = match self.talk.at {
                    At::Opens { ended } if n == self.talk.n => ended,
                    _ => return ear.map_or_else(|_| Task::none(), away),
                };
                self.talk.at = At::Rest;
                match ear {
                    Ok(ear) if ended => return away(ear),
                    Ok(ear) => self.talk.at = At::Listens(ear),
                    Err(why) => self.voice_failed(why.words().to_owned()),
                }
            }
            VoiceMsg::Drop => {
                self.talk.held = None;
                self.talk.n += 1;
                if let At::Listens(ear) = std::mem::take(&mut self.talk.at) {
                    return away(ear);
                }
            }
            VoiceMsg::Written(n, said) => {
                if n != self.talk.n {
                    return Task::none();
                }
                self.talk.at = At::Rest;
                match said {
                    Ok(words) if words.is_empty() => {}
                    Ok(words) => return self.said_aloud(&words),
                    Err(why) => self.voice_failed(why),
                }
            }
            VoiceMsg::Clide(Dictation::Level(loud)) => self.talk.loud.store(loud.to_bits(), Ordering::Relaxed),
            VoiceMsg::Clide(does) => self.talk.clide = Some(does),
            VoiceMsg::Key(words) => self.talk.typed = words,
            VoiceMsg::KeepKey => {
                let key = std::mem::take(&mut self.talk.typed).trim().to_owned();
                if !key.is_empty() {
                    self.keep_key(key);
                }
            }
            VoiceMsg::ForgetKey => self.keep_key(String::new()),
            set => {
                let voice = &mut self.store.state.settings.voice;
                match set {
                    VoiceMsg::On(on) => voice.on = on,
                    VoiceMsg::By(by) => voice.clide = by == Backend::Clide,
                    // (Nothing but digits is a port, and nothing at all is none.)
                    VoiceMsg::Port(words) => match (words.trim().is_empty(), words.trim().parse()) {
                        (true, _) => voice.port = 0,
                        (_, Ok(port)) => voice.port = port,
                        _ => {}
                    },
                    VoiceMsg::Server(words) => voice.server = words,
                    VoiceMsg::Model(words) => voice.model = words,
                    VoiceMsg::Language(words) => voice.language = words,
                    _ => {}
                }
                // What was wrong before may be right now.
                (self.talk.trouble, self.talk.clide) = (None, None);
                self.persist();
                if !self.settings().voice.on && self.talk.listens() {
                    return self.voice_update(VoiceMsg::Drop);
                }
            }
        }
        Task::none()
    }

    fn keep_key(&mut self, key: String) {
        let by = self.settings().voice.clide;
        let keys = &mut self.talk.keys;
        *if by { &mut keys.clide } else { &mut keys.server } = key;
        (self.talk.trouble, self.talk.clide) = (None, None);
        if let Err(why) = self.talk.keys.write(&home_dir()) {
            self.failed("Could not keep the key", why);
        }
    }

    fn voice_failed(&mut self, why: String) {
        self.failed("Voice input", &why);
        self.talk.trouble = Some(why);
    }

    fn listen(&mut self, thread: String) -> Task<Msg> {
        self.talk.trouble = None;
        // Nobody should talk for a minute and then be told that a setting is missing.
        if let Some(why) = self.settings().voice.missing() {
            self.voice_failed(why);
            return Task::none();
        }
        self.talk.n += 1;
        (self.talk.thread, self.talk.held, self.talk.at) = (thread, Some(Instant::now()), At::Opens { ended: false });
        let n = self.talk.n;
        let opened = async { tokio::task::spawn_blocking(Ear::open).await.unwrap_or(Err(Deaf::Failed)) };
        Task::perform(opened, move |ear| Msg::Voice(VoiceMsg::Opened(n, Arc::new(Mutex::new(Some(ear))))))
    }

    /// The left button was let go of, wherever the pointer is.
    pub(crate) fn voice_let_go(&mut self) -> Task<Msg> {
        match self.talk.held.take() {
            Some(since) if since.elapsed() >= HELD => self.write_voice(),
            _ => Task::none(),
        }
    }

    /// Ends the recording and has it written down.
    fn write_voice(&mut self) -> Task<Msg> {
        let ear = match std::mem::take(&mut self.talk.at) {
            At::Listens(ear) => ear,
            At::Opens { .. } => {
                self.talk.at = At::Opens { ended: true };
                return Task::none();
            }
            other => {
                self.talk.at = other;
                return Task::none();
            }
        };
        self.talk.at = At::Writes;
        let voice = self.settings().voice.clone();
        let (n, key, dir) = (self.talk.n, self.talk.keys.of(&voice).to_owned(), home_dir());
        let written = async move {
            let samples = tokio::task::spawn_blocking(move || ear.close()).await.unwrap_or_default();
            if is_slip(&samples) {
                return Ok(String::new());
            }
            write_down(&voice, &key, &samples, &dir).await.map_err(|why| why.to_string())
        };
        Task::perform(written, move |said| Msg::Voice(VoiceMsg::Written(n, said)))
    }

    /// The words go in where the caret is, in the thread they were meant for.
    fn said_aloud(&mut self, words: &str) -> Task<Msg> {
        let thread = std::mem::take(&mut self.talk.thread);
        if self.active_thread.as_deref() == Some(thread.as_str()) {
            return self.put_in(words);
        }
        // Another one is on screen by now: they wait at the end of what is written there.
        if let Some(thread) = self.store.thread_mut(&thread) {
            let gap = if thread.draft.is_empty() || thread.draft.ends_with(char::is_whitespace) { "" } else { " " };
            thread.draft.push_str(&format!("{gap}{words} "));
            self.persist();
        }
        Task::none()
    }

    /// Every few seconds: one that has no room for more ends by itself.
    pub(crate) fn voice_beat(&mut self) -> Task<Msg> {
        match &self.talk.at {
            At::Listens(ear) if ear.full() => self.write_voice(),
            _ => Task::none(),
        }
    }

    /// What the light in this composer follows, if it is on. `here`: it has the focus.
    pub(crate) fn voice_sound(&self, thread: &str, here: bool) -> Option<Sound> {
        if self.settings().calm || !self.settings().voice.on {
            return None;
        }
        let mine = self.talk.thread == thread;
        match (&self.talk.at, self.talk.clide) {
            (At::Listens(ear), _) if mine => Some(Sound::Voice(Arc::new(ear.level()))),
            (At::Opens { ended: false }, _) if mine => Some(Sound::Voice(Arc::new(|| 0.0))),
            (At::Writes, _) if mine => Some(Sound::Writes),
            (At::Rest, Some(Dictation::Listens)) if here && self.focused => {
                let loud = self.talk.loud.clone();
                Some(Sound::Voice(Arc::new(move || f32::from_bits(loud.load(Ordering::Relaxed)))))
            }
            (At::Rest, Some(Dictation::Writes)) if here && self.focused => Some(Sound::Writes),
            _ => None,
        }
    }

    /// Tells what Clide does while that is where voices go.
    pub(crate) fn voice_line(&self) -> Subscription<Msg> {
        let voice = &self.settings().voice;
        if !voice.on || !voice.clide || voice.port == 0 || self.talk.keys.clide.is_empty() {
            return Subscription::none();
        }
        Subscription::run_with(Line { port: voice.port, key: self.talk.keys.clide.clone(), loud: self.talk.loud.clone() }, |line| {
            let (port, key, loud) = (line.port, line.key.clone(), line.loud.clone());
            iced::stream::channel(16, async move |mut out| {
                polaris_core::voice::follow(port, &key, |does| match does {
                    // The light looks for itself; the window need not hear of it.
                    Dictation::Level(now) => {
                        loud.store(now.to_bits(), Ordering::Relaxed);
                        true
                    }
                    does => out.try_send(Msg::Voice(VoiceMsg::Clide(does))).is_ok_and(|()| true) || !out.is_closed(),
                })
                .await;
                std::future::pending().await
            })
        })
    }

    // -- how it looks -------------------------------------------------------

    /// The button for it, where it is turned on.
    pub(crate) fn voice_button<'a>(&'a self, t: Tokens, thread: &'a str) -> Option<El<'a>> {
        if !self.settings().voice.on {
            return None;
        }
        let mine = self.talk.thread == thread;
        let (listens, writes) = (mine && self.talk.listens(), mine && matches!(self.talk.at, At::Writes));
        let trouble = self.talk.trouble.as_deref().filter(|_| mine);
        let (ink, base, over) = match listens {
            true => (t.primary_text, fade(t.primary, 0.14), fade(t.primary, 0.2)),
            false => (if writes { t.primary_text } else { t.muted_foreground }, Color::TRANSPARENT, t.accent),
        };
        let mark: El<'a> = if writes { iced::widget::canvas(Bars(ink)).width(t.s(16.0)).height(t.s(16.0)).into() } else { icon("mic", t.s(16.0), ink).into() };
        let mut face = stack![container(mark).center(t.s(32.0))];
        if trouble.is_some() {
            // The last failure stays marked until the next start; the hint says what it was.
            let dot = container(space().width(t.s(6.0)).height(t.s(6.0))).style(move |_| surface(t.error, Color::TRANSPARENT, 999.0));
            face = face.push(container(dot).width(t.s(32.0)).height(t.s(32.0)).align_x(Alignment::End).padding(iced::Padding { top: t.s(4.0), right: t.s(4.0), ..Default::default() }));
        }
        let face = crate::anim::hover(face, over, t.s(16.0)).base(base, None, iced::Shadow::default());
        let mut button = mouse_area(face);
        if !writes {
            button = button.on_press(Msg::Voice(VoiceMsg::Press(thread.to_owned()))).interaction(iced::mouse::Interaction::Pointer);
        }
        let says = match (trouble, writes, listens) {
            (Some(why), ..) => why,
            (_, true, _) => "Transcribing",
            (_, _, true) => "Release or click to transcribe · Esc cancels",
            _ => "Hold to talk, or click to start",
        };
        Some(ui::tip(t, button, says, None, Position::Top))
    }

    /// Settings → General: the switch, and whom to ask.
    pub(crate) fn voice_card(&self, t: Tokens) -> El<'_> {
        use crate::settings_view::{card, setting_row, sw};
        let voice = &self.settings().voice;
        let send = |m: VoiceMsg| Msg::Voice(m);
        let mut rows = vec![setting_row(
            t,
            "Voice input",
            "A push-to-talk button in the composer: hold to talk, release to transcribe into the prompt. Audio is kept only for that one request.",
            sw(t, voice.on, move |on| send(VoiceMsg::On(on))),
        )];
        if voice.on {
            let field = |hint: &'static str, value: &str, width: f32, on: fn(String) -> VoiceMsg| {
                container(crate::fields::input(hint, value, move |s| Msg::Voice(on(s)), |i| i.font(crate::uifont::current()).size(t.s(14.0)).padding(6).style(move |_, s| input_style(t, s)))).width(t.s(width)).into()
            };
            // Clide is a program for the Mac. Whoever chose it elsewhere still sees it.
            let by = if voice.clide { Backend::Clide } else { Backend::Server };
            if cfg!(target_os = "macos") || voice.clide {
                rows.push(setting_row(t, "Transcribe with", "Who writes down what you say.", ghost_pick(t, vec![Backend::Clide, Backend::Server], Some(by), move |by| send(VoiceMsg::By(by))).into()));
            }
            if voice.clide {
                let port = if voice.port == 0 { String::new() } else { voice.port.to_string() };
                rows.push(setting_row(
                    t,
                    "Local API port",
                    "Turn on Settings → Developer → Local API in Clide. Polaris talks to it on 127.0.0.1 only, and glows while Clide's own dictation listens.",
                    field("From Clide", &port, 128.0, VoiceMsg::Port),
                ));
                rows.push(self.key_row(t, "Token", "clide_…", &self.talk.keys.clide));
            } else {
                rows.push(setting_row(
                    t,
                    "Server URL",
                    "Your recording is sent to this server. A local one (for example whisper.cpp) keeps it on your machine.",
                    field("http://localhost:8080/v1", &voice.server, 256.0, VoiceMsg::Server),
                ));
                rows.push(setting_row(t, "Model", "What the server calls the model that writes it down.", field("whisper-1", &voice.model, 192.0, VoiceMsg::Model)));
                rows.push(self.key_row(t, "API key", "Optional", &self.talk.keys.server));
            }
            rows.push(setting_row(t, "Language", "Two letters, such as en. Without them it is found out.", field("Detect", &voice.language, 128.0, VoiceMsg::Language)));
        }
        card(t, Some("Voice input"), rows)
    }

    /// A key is typed once and never shown again.
    fn key_row<'a>(&'a self, t: Tokens, title: &'static str, hint: &'static str, kept: &str) -> El<'a> {
        let there = !kept.is_empty();
        let keep = Msg::Voice(VoiceMsg::KeepKey);
        let typed = !self.talk.typed.trim().is_empty();
        let done = keep.clone();
        let field = crate::fields::input(if there { "Saved (paste to replace)" } else { hint }, &self.talk.typed, |s| Msg::Voice(VoiceMsg::Key(s)), |i| {
            i.font(crate::uifont::current()).secure(true).on_submit(done).size(t.s(14.0)).padding(6).style(move |_, s| input_style(t, s))
        });
        let line = row![container(field).width(t.s(200.0)), ui::btn("Save").on_maybe(typed.then_some(keep)).el(t)]
            .push(there.then(|| ui::btn("Forget").ghost().on(Msg::Voice(VoiceMsg::ForgetKey)).el(t)))
            .spacing(8)
            .align_y(Alignment::Center);
        let note = if there { "Kept in Polaris's folder in a file of its own that only you can read. Polaris never shows it again." } else { "It is kept in a file of its own that only you can read, never with the settings." };
        crate::settings_view::setting_row(t, title, note, line.into())
    }
}

/// Where Clide tells what it does. One of its own for each port and token.
struct Line {
    port: u16,
    key: String,
    loud: Arc<AtomicU32>,
}

impl Hash for Line {
    fn hash<H: Hasher>(&self, state: &mut H) {
        ("clide", self.port, &self.key).hash(state);
    }
}

/// Three bars that come and go one after the other.
struct Bars(Color);

impl canvas::Program<Msg> for Bars {
    type State = Option<Instant>;

    fn update(&self, began: &mut Option<Instant>, event: &iced::Event, _: iced::Rectangle, _: iced::mouse::Cursor) -> Option<canvas::Action<Msg>> {
        let iced::Event::Window(iced::window::Event::RedrawRequested(now)) = event else { return None };
        began.get_or_insert(*now);
        Some(canvas::Action::request_redraw())
    }

    fn draw(&self, began: &Option<Instant>, renderer: &iced::Renderer, _: &iced::Theme, bounds: iced::Rectangle, _: iced::mouse::Cursor) -> Vec<canvas::Geometry> {
        let secs = began.map_or(0.0, |began| began.elapsed().as_secs_f32());
        let k = bounds.width / 16.0;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        for (n, x) in [3.25, 7.25, 11.25].into_iter().enumerate() {
            // `animate-pulse`: half of it is left once in two seconds.
            let a = 0.75 + 0.25 * ((secs - n as f32 * 0.16) * std::f32::consts::PI).cos();
            frame.fill(&Path::rounded_rectangle(Point::new(x * k, 5.0 * k), Size::new(1.5 * k, 6.0 * k), (0.75 * k).into()), Color { a: self.0.a * a, ..self.0 });
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::text_editor::{Action, Edit};
    use polaris_core::model::ProviderKind;
    use std::io::{BufRead, BufReader, Read, Write};

    #[test]
    fn what_is_said_comes_into_the_composer() {
        crate::alone::run_with_curl("voice::tests::from_the_button_to_the_words");
    }

    /// A server that gives these answers, one after the other, and says what it was asked.
    fn server(answers: &'static [&'static str]) -> (u16, std::sync::mpsc::Receiver<String>) {
        let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let (tell, asked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for answer in answers {
                let (line, _) = server.accept().unwrap();
                let mut line = BufReader::new(line);
                let (mut head, mut long) = (String::new(), 0);
                loop {
                    let mut words = String::new();
                    line.read_line(&mut words).unwrap();
                    if words.trim().is_empty() {
                        break;
                    }
                    long = words.to_ascii_lowercase().strip_prefix("content-length:").map_or(long, |n| n.trim().parse().unwrap());
                    head.push_str(&words);
                }
                line.read_exact(&mut vec![0; long]).unwrap();
                let _ = tell.send(head);
                write!(line.get_mut(), "HTTP/1.1 {answer}").unwrap();
            }
        });
        (port, asked)
    }

    #[ignore = "what_is_said_comes_into_the_composer runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn from_the_button_to_the_words() {
        let Some(dir) = crate::alone::folder() else { return };
        // Two seconds of somebody who hums.
        let spoken = dir.join("spoken.raw");
        std::fs::write(&spoken, (0..32_000i32).flat_map(|n| (((n % 80) - 40) * 300).to_le_bytes()[..2].to_vec()).collect::<Vec<u8>>()).unwrap();
        // SAFETY: nothing else looks at the environment yet.
        unsafe { std::env::set_var("POLARIS_VOICE_FROM", &spoken) };
        let (port, asked) = server(&[
            "200 OK\r\nConnection: close\r\n\r\n{\"text\": \"tide table.\"}",
            "200 OK\r\nConnection: close\r\n\r\n{\"text\": \"For the other one.\"}",
            "503 No\r\nConnection: close\r\n\r\n{\"error\": {\"message\": \"The model is loading\"}}",
        ]);
        let work = dir.join("harbor");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        let [one, two] = [(); 2].map(|()| app.store.add_thread(&project, ProviderKind::Claude).unwrap());
        drop(app.update(Msg::SelectThread(one.clone())));
        async fn tell(app: &mut App, m: VoiceMsg) {
            let task = app.update(Msg::Voice(m));
            crate::alone::see_through(app, task).await;
        }
        async fn let_go(app: &mut App) {
            let task = app.update(Msg::Panel(crate::panel::PanelMsg::Drag(false)));
            crate::alone::see_through(app, task).await;
        }
        let talk = || tokio::time::sleep(Duration::from_millis(700));
        let press = |id: &str| VoiceMsg::Press(id.to_owned());
        assert!(app.voice_button(app.tokens(), &one).is_none(), "it is off at first");
        tell(&mut app, VoiceMsg::On(true)).await;
        assert!(app.voice_button(app.tokens(), &one).is_some());

        // Nobody was named who could write it down: that is said before anybody talks.
        tell(&mut app, press(&one)).await;
        assert!(!app.talk.listens() && app.talk.trouble.as_deref() == Some("Set an http(s) transcription server URL in Settings."), "{:?}", app.talk.trouble);
        tell(&mut app, VoiceMsg::Server(format!("http://127.0.0.1:{port}/v1"))).await;
        assert_eq!(app.talk.trouble, None);
        tell(&mut app, VoiceMsg::Key(" sk-tide \n".into())).await;
        tell(&mut app, VoiceMsg::KeepKey).await;
        assert_eq!((app.talk.keys.server.as_str(), app.talk.typed.as_str()), ("sk-tide", ""));
        app.store.save_now().unwrap();
        let state = std::fs::read_to_string(home_dir().join("rust-state.json")).unwrap();
        assert!(state.contains(&format!("127.0.0.1:{port}")) && !state.contains("sk-tide"), "a key has no place among the settings");
        assert_eq!(Keys::read(&home_dir()), app.talk.keys);

        // Held down while one talks.
        drop(app.update(Msg::Editor(Action::Edit(Edit::Paste(Arc::new("Rename the".into()))))));
        tell(&mut app, press(&one)).await;
        assert!(app.talk.listens() && matches!(app.voice_sound(&one, true), Some(Sound::Voice(_))) && app.voice_sound(&two, true).is_none());
        talk().await;
        let_go(&mut app).await;
        assert_eq!(app.editor.text().trim_end_matches('\n'), "Rename the tide table. ");
        assert!(asked.recv().unwrap().contains("Authorization: Bearer sk-tide"));
        assert!(matches!(app.talk.at, At::Rest) && app.voice_sound(&one, true).is_none());

        // A click turns it on, and it stays on. Escape throws it away.
        tell(&mut app, press(&one)).await;
        let_go(&mut app).await;
        assert!(app.talk.listens());
        talk().await;
        let task = app.update(Msg::Escape);
        crate::alone::see_through(&mut app, task).await;
        assert!(!app.talk.listens() && asked.try_recv().is_err());

        // The next click ends it. Another thread is on screen when the words come.
        tell(&mut app, press(&one)).await;
        let_go(&mut app).await;
        talk().await;
        let writes = app.update(Msg::Voice(press(&one)));
        assert!(matches!(app.voice_sound(&one, true), Some(Sound::Writes)));
        drop(app.update(Msg::SelectThread(two.clone())));
        crate::alone::see_through(&mut app, writes).await;
        assert_eq!(app.thread(&one).unwrap().draft, "Rename the tide table. For the other one. ");
        assert_eq!(app.editor.text().trim(), "");
        asked.recv().unwrap();

        // What went wrong stays at the button until the next try.
        tell(&mut app, press(&two)).await;
        talk().await;
        let_go(&mut app).await;
        assert_eq!(app.talk.trouble.as_deref(), Some("The model is loading"));
        // A slip of the finger is nothing: nobody is asked.
        asked.recv().unwrap();
        tell(&mut app, press(&two)).await;
        assert_eq!(app.talk.trouble, None);
        tell(&mut app, press(&two)).await;
        assert!(matches!(app.talk.at, At::Rest) && app.talk.trouble.is_none() && asked.try_recv().is_err());

        // Clide listens by itself: the composer with the focus has the light, but not in Calm mode.
        app.focused = true;
        tell(&mut app, VoiceMsg::Clide(Dictation::Listens)).await;
        tell(&mut app, VoiceMsg::Clide(Dictation::Level(0.5))).await;
        let Some(Sound::Voice(loud)) = app.voice_sound(&two, true) else { panic!("it is dark") };
        assert_eq!(loud(), 0.5);
        assert!(app.voice_sound(&one, false).is_none());
        app.store.state.settings.calm = true;
        assert!(app.voice_sound(&two, true).is_none());
        tell(&mut app, VoiceMsg::ForgetKey).await;
        assert!(!home_dir().join(polaris_core::voice::KEYS).exists());
    }
}
