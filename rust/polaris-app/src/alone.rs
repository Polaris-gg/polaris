//! For tests with the whole app. It reads its folder from the environment, which all tests of a
//! program share. So such a test starts itself again as a process of its own, with folders of its
//! own and no agent on its path.

use crate::app::App;
use iced::advanced::{clipboard, mouse, renderer::Headless};
use iced::{Event, Point, window};
use iced_runtime::user_interface::{Cache, UserInterface};
use std::path::PathBuf;

const FOLDER: &str = "POLARIS_TEST_ALONE";

/// Runs `test`, which is ignored otherwise, in a process of its own.
pub fn run(test: &str) {
    let dir = std::env::temp_dir().join(format!("polaris-{}-{}", test.replace("::", "-"), std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home")).unwrap();
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--ignored", "--nocapture"])
        .env(FOLDER, &dir)
        .env("POLARIS_HOME", dir.join("polaris"))
        .env("POLARIS_NO_DESKTOP_ENTRY", "1")
        .envs(["HOME", "USERPROFILE", "XDG_CONFIG_HOME", "APPDATA", "LOCALAPPDATA"].map(|k| (k, dir.join("home"))))
        .env("PATH", dir.join("home"))
        .output()
        .unwrap();
    let said = format!("{}\n{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
    assert!(run.status.success() && said.contains("1 passed"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The folder of such a process. Without one, the test would use the state of whoever runs the
/// tests.
pub fn folder() -> Option<PathBuf> {
    std::env::var_os(FOLDER).map(PathBuf::from)
}

/// The mouse in the app's window, which is in memory only (`headless.rs`): the app is told what it
/// does as by a real one, and shows what comes of it before the next thing happens.
pub struct Hand {
    renderer: iced::Renderer,
    cache: Cache,
}

impl Hand {
    pub async fn new() -> Self {
        let renderer = <iced::Renderer as Headless>::new(iced::Font::DEFAULT, 16.0.into(), Some("tiny-skia")).await;
        Self { renderer: renderer.expect("tiny-skia needs no window"), cache: Cache::new() }
    }

    fn does(&mut self, app: &mut App, at: Point, event: Event) {
        let mut said = vec![];
        let mut ui = UserInterface::build(app.view(), app.window, std::mem::take(&mut self.cache), &mut self.renderer);
        let _ = ui.update(&[event], mouse::Cursor::Available(at), &mut self.renderer, &mut clipboard::Null, &mut said);
        self.cache = ui.into_cache();
        said.into_iter().for_each(|msg| drop(app.update(msg)));
    }

    /// The window is shown, and the app learns where its buttons are.
    pub fn look(&mut self, app: &mut App) {
        self.does(app, Point::ORIGIN, Event::Window(window::Event::RedrawRequested(std::time::Instant::now())));
    }

    pub fn press(&mut self, app: &mut App, at: Point) {
        self.does(app, at, Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)));
    }

    pub fn release(&mut self, app: &mut App, at: Point) {
        self.does(app, at, Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)));
    }
}
