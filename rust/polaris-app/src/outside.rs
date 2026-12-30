//! A thread's news for somebody who is not at the window: the system's own notification, the number
//! on the icon (both `polaris_core::system_notes`), and the button in the taskbar that flashes.

use crate::app::{App, Msg};
use iced::Task;
use iced::futures::SinkExt;
use iced::window::{self, UserAttention};
use polaris_core::notify::News;
use polaris_core::system_notes::{BADGE, Desk, Origin, Pressed};

#[derive(Clone, Debug)]
pub enum OutsideMsg {
    /// `window` is what the system calls the window.
    Show { window: u64, thread: String, news: News, title: String },
    Pressed(Pressed),
}

const ORIGIN: Origin = Origin { id: crate::desktop_entry::APP_ID, name: "Polaris Rust", icon: crate::desktop_entry::ICON_PNG, badge };

impl App {
    pub fn tell_outside(&self, thread: String, news: News, title: String) -> Task<Msg> {
        // The taskbar's button flashes, the dock's icon jumps.
        let calls = window::latest().and_then(|id| window::request_user_attention(id, Some(UserAttention::Informational)));
        let shows = window::latest().and_then(window::raw_id::<Msg>).map(move |window| Msg::Outside(OutsideMsg::Show { window, thread: thread.clone(), news, title: title.clone() }));
        Task::batch([calls, shows])
    }

    pub fn outside_update(&mut self, msg: OutsideMsg) -> Task<Msg> {
        match msg {
            // Back at the window in the meantime.
            OutsideMsg::Show { .. } if self.focused => Task::none(),
            OutsideMsg::Show { window, thread, news, title } => {
                // The first one opens the way.
                let hears = if self.outside.is_open() { Task::none() } else { self.open_outside(window) };
                self.outside.show(&thread, news.title(), &title);
                hears
            }
            OutsideMsg::Pressed(Pressed { thread, token }) => {
                #[cfg(target_os = "linux")]
                if let Some(token) = token {
                    winit::platform::wayland::hand_activation_token(token);
                }
                #[cfg(not(target_os = "linux"))]
                drop(token);
                let front = window::latest().and_then(|id| Task::batch([window::minimize(id, false), window::gain_focus(id)]));
                let open = if self.thread(&thread).is_some() { self.update_inner(Msg::SelectThread(thread)) } else { Task::none() };
                Task::batch([front, open])
            }
        }
    }

    /// What comes back hears of the presses for as long as the app runs.
    fn open_outside(&mut self, window: u64) -> Task<Msg> {
        // No test shows anything on the desktop it runs on.
        if cfg!(test) {
            return Task::none();
        }
        let (tell, mut presses) = tokio::sync::mpsc::unbounded_channel();
        self.outside = Desk::open(ORIGIN, window, move |pressed| drop(tell.send(pressed)));
        let stream = iced::stream::channel(1, async move |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
            while let Some(pressed) = presses.recv().await {
                let _ = out.send(Msg::Outside(OutsideMsg::Pressed(pressed))).await;
            }
        });
        Task::run(stream, |m| m)
    }
}

/// The number on the taskbar's icon: white in a red circle, as the Electron app draws it.
fn badge(n: usize) -> Option<Vec<u8>> {
    let number = match n {
        0 => return None,
        1..=9 => format!(r#"<path d="{}"/>"#, DIGITS[n - 1]),
        _ => format!(r#"<path transform="translate(-4.5 6) scale(.82)" d="{}"/><path d="M39 32H51M45 26V38"/>"#, DIGITS[8]),
    };
    let doc = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><circle cx="32" cy="32" r="28" fill="#e5484d"/><g fill="none" stroke="#fff" stroke-width="5.5" stroke-linecap="round" stroke-linejoin="round">{number}</g></svg>"##
    );
    crate::icons::raster(doc.as_bytes(), BADGE)
}

/// 1 to 9 as strokes, 28 high around the middle of a square of 64.
const DIGITS: [&str; 9] = [
    "M26 23.5 33.5 18V46",
    "M23.5 25C24 15.5 40 15.5 40 25.5C40 32 31 38 23.5 46H41",
    "M24 21.5C28 15.5 39.5 17 39.5 24.5C39.5 29 36 31.3 31 31.3C36.5 31.3 40.8 33.5 40.8 38.7C40.8 47.5 27.5 48.5 23 42",
    "M36.5 46V18L22 38.5H42",
    "M39 18H26.5L25 31C29 27.5 40.8 27.5 40.8 37C40.8 47.5 27.5 48.5 23 42",
    "M38.5 21C33 14.5 23.3 19 23.3 34C23.3 50 41 49 41 37C41 26 26.5 26 23.6 35",
    "M23 18H41L30 46",
    "M32 31C21.5 31 21.5 18 32 18C42.5 18 42.5 31 32 31C20 31 20 46 32 46C44 46 44 31 32 31Z",
    "M25.5 43C31 49.5 40.7 45 40.7 30C40.7 14 23 15 23 27C23 38 37.5 38 40.4 29",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_white_in_a_red_circle() {
        let at = |picture: &[u8], x: usize, y: usize| <[u8; 4]>::try_from(&picture[(y * BADGE as usize + x) * 4..][..4]).unwrap();
        for n in [1, 4, 9, 10, 250] {
            let picture = badge(n).unwrap();
            assert_eq!(picture.len(), (BADGE * BADGE * 4) as usize);
            assert_eq!(at(&picture, 0, 0)[3], 0);
            assert_eq!(at(&picture, 16, 3), [0xe5, 0x48, 0x4d, 255]);
            assert!(picture.as_chunks::<4>().0.iter().filter(|p| p[1] > 240 && p[3] == 255).count() > 20, "no number in {n}");
        }
        assert_eq!(badge(10), badge(250));
        assert!(badge(0).is_none());
    }

    #[test]
    fn a_press_opens_its_thread() {
        crate::alone::run("outside::tests::pressed");
    }

    #[test]
    #[ignore = "the test above runs it, as a process of its own"]
    fn pressed() {
        let Some(dir) = crate::alone::folder() else { return };
        let (mut app, _) = App::new();
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let project = app.store.add_project(&work).unwrap();
        let [one, two] = [(); 2].map(|()| app.store.add_thread(&project, polaris_core::model::ProviderKind::Claude).unwrap());
        drop(app.update(Msg::SelectThread(one.clone())));
        let press = |thread: &str| Msg::Outside(OutsideMsg::Pressed(Pressed { thread: thread.to_owned(), token: None }));
        drop(app.update(press(&two)));
        assert_eq!(app.active_thread.as_deref(), Some(two.as_str()));
        // One that is gone by now.
        drop(app.update(press("thread-gone")));
        assert_eq!(app.active_thread.as_deref(), Some(two.as_str()));
    }
}
