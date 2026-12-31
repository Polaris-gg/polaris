//! For tests with the whole app. It reads its folder from the environment, which all tests of a
//! program share. So such a test starts itself again as a process of its own, with folders of its
//! own and no agent on its path.

use crate::app::{App, Msg};
use iced::advanced::{clipboard, mouse, renderer::Headless};
use iced::futures::{StreamExt, stream::SelectAll};
use iced::{Event, Point, Task, window};
use iced_runtime::user_interface::{Cache, UserInterface};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const FOLDER: &str = "POLARIS_TEST_ALONE";

/// Runs `test`, which is ignored otherwise, in a process of its own.
pub fn run(test: &str) {
    run_with(test, |home| home.into());
}

/// The same with git on its path, but without what else is there: that can be an agent.
pub fn run_with_git(test: &str) {
    run_with(test, |home| {
        let git = put_on_path(home, "git");
        if cfg!(unix) {
            return home.into();
        }
        // Git for Windows works only from its own folder. It needs the shell that came with it.
        let shell = git.ancestors().map(|dir| dir.join("bin")).find(|dir| dir.join("sh.exe").is_file());
        std::env::join_paths(git.parent().map(Path::to_owned).into_iter().chain(shell)).unwrap()
    });
}

/// The same with `curl` on its path. Windows finds its own there without one.
pub fn run_with_curl(test: &str) {
    run_with(test, |home| {
        put_on_path(home, "curl");
        home.into()
    });
}

/// Finds a program of this computer, and on Unix puts it into the only folder that is on the path.
#[cfg_attr(not(unix), allow(unused_variables))]
fn put_on_path(home: &Path, program: &str) -> PathBuf {
    let name = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    let found = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|dir| dir.join(&name)).find(|file| file.is_file());
    let found = found.unwrap_or_else(|| panic!("{program} is not on the path"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&found, home.join(name)).unwrap();
    found
}

fn run_with(test: &str, path: impl Fn(&Path) -> OsString) {
    let dir = std::env::temp_dir().join(format!("polaris-{}-{}", test.replace("::", "-"), std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home")).unwrap();
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--ignored", "--nocapture"])
        .env(FOLDER, &dir)
        .env("POLARIS_HOME", dir.join("polaris"))
        .env("POLARIS_NO_DESKTOP_ENTRY", "1")
        .envs(["HOME", "USERPROFILE", "XDG_CONFIG_HOME", "APPDATA", "LOCALAPPDATA"].map(|k| (k, dir.join("home"))))
        .env("PATH", path(&dir.join("home")))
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

/// Does what the app asked for, and what comes of that, until there is nothing left to do.
pub async fn see_through(app: &mut App, task: Task<Msg>) {
    let mut work = SelectAll::new();
    work.extend(iced_runtime::task::into_stream(task));
    while let Some(action) = work.next().await {
        if let iced_runtime::Action::Output(msg) = action {
            work.extend(iced_runtime::task::into_stream(app.update(msg)));
        }
    }
}

/// These keys are pressed ("ctrl+k"), and the app hears of them as from its window. `taken`: a
/// field took them for itself.
pub fn keys(app: &mut App, words: &str, taken: bool) {
    let status = if taken { iced::event::Status::Captured } else { iced::event::Status::Ignored };
    for event in crate::shot::told(words) {
        for hear in [crate::app::hear_keys, crate::app::hear_rest] {
            hear(event.clone(), status, window::Id::unique()).into_iter().for_each(|msg| drop(app.update(msg)));
        }
    }
}

/// The mouse in the app's window, which is in memory only (`headless.rs`): the app is told what it
/// does as by a real one, and shows what comes of it before the next thing happens.
pub struct Hand {
    renderer: iced::Renderer,
    cache: Cache,
    /// What was copied.
    pub board: Board,
}

/// A clipboard of its own, so that a test leaves the computer's alone.
#[derive(Default)]
pub struct Board(pub Option<String>);

impl iced::advanced::Clipboard for Board {
    fn read(&self, _kind: clipboard::Kind) -> Option<String> {
        self.0.clone()
    }

    fn write(&mut self, _kind: clipboard::Kind, words: String) {
        self.0 = Some(words);
    }
}

impl Hand {
    pub async fn new() -> Self {
        let renderer = <iced::Renderer as Headless>::new(iced::Font::DEFAULT, 16.0.into(), Some("tiny-skia")).await;
        Self { renderer: renderer.expect("tiny-skia needs no window"), cache: Cache::new(), board: Board::default() }
    }

    /// Whether something in the window took it for itself.
    fn does(&mut self, app: &mut App, at: Point, event: Event) -> iced::event::Status {
        let mut said = vec![];
        let mut ui = UserInterface::build(app.view(), app.window, std::mem::take(&mut self.cache), &mut self.renderer);
        let (_, taken) = ui.update(&[event], mouse::Cursor::Available(at), &mut self.renderer, &mut self.board, &mut said);
        self.cache = ui.into_cache();
        said.into_iter().for_each(|msg| drop(app.update(msg)));
        taken[0]
    }

    /// These keys are pressed ("ctrl+b"): what has the focus hears of them first, then the app.
    pub fn keys(&mut self, app: &mut App, words: &str) {
        for event in crate::shot::told(words) {
            let status = self.does(app, Point::new(-1.0, -1.0), event.clone());
            for hear in [crate::app::hear_keys, crate::app::hear_rest] {
                hear(event.clone(), status, window::Id::unique()).into_iter().for_each(|msg| drop(app.update(msg)));
            }
        }
    }

    /// These words are typed.
    pub fn types(&mut self, app: &mut App, words: &str) {
        for c in words.chars() {
            let key = match c {
                ' ' => "space".to_owned(),
                '\n' => "enter".to_owned(),
                c if c.is_uppercase() => format!("shift+{}", c.to_lowercase()),
                c => c.to_string(),
            };
            self.keys(app, &key);
        }
    }

    /// This field gets the focus.
    pub fn focus(&mut self, app: &App, field: iced::widget::Id) {
        let mut ui = UserInterface::build(app.view(), app.window, std::mem::take(&mut self.cache), &mut self.renderer);
        ui.operate(&self.renderer, &mut iced::advanced::widget::operation::focusable::focus::<()>(field));
        self.cache = ui.into_cache();
    }

    /// Where the window has the first of these containers. In a list that scrolls, it is told as
    /// if the list stood at its top.
    pub fn find(&mut self, app: &App, names: &[iced::widget::Id]) -> Option<iced::Rectangle> {
        let mut ui = UserInterface::build(app.view(), app.window, std::mem::take(&mut self.cache), &mut self.renderer);
        let mut find = crate::anim::Find::of(names);
        ui.operate(&self.renderer, &mut find);
        self.cache = ui.into_cache();
        find.first()
    }

    /// The window is shown, and the app learns where its buttons are.
    pub fn look(&mut self, app: &mut App) {
        self.does(app, Point::ORIGIN, Event::Window(window::Event::RedrawRequested(std::time::Instant::now())));
    }

    pub fn press(&mut self, app: &mut App, at: Point) {
        self.does(app, at, Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)));
    }

    /// The wheel is turned, up with a positive number of `lines`.
    pub fn wheel(&mut self, app: &mut App, at: Point, lines: f32) {
        self.does(app, at, Event::Mouse(mouse::Event::WheelScrolled { delta: mouse::ScrollDelta::Lines { x: 0.0, y: lines } }));
    }

    /// The app hears of it, too.
    pub fn moves(&mut self, app: &mut App, to: Point) {
        drop(app.update(Msg::CursorMoved(to)));
        self.does(app, to, Event::Mouse(mouse::Event::CursorMoved { position: to }));
    }

    pub fn release(&mut self, app: &mut App, at: Point) {
        self.does(app, at, Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)));
    }
}
