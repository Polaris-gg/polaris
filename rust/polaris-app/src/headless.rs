//! Developer hook: the app without a window. With `POLARIS_SHOT_NO_WINDOW=1` next to `POLARIS_SHOT`
//! (`shot.rs`) the same program runs, but it is drawn into memory only. A picture can then be taken
//! where there is no desktop: over SSH, in a service, on a build machine.
//!
//! Messages, tasks, timers, subscriptions and the script's pointer work as in the window. Missing is
//! what only the system's window has: a place on the screen, dragging, being hidden. The clipboard is
//! one of its own, so a run leaves the machine's alone; the last text that was copied is in
//! `<POLARIS_SHOT>.copied`.

use iced::advanced::clipboard::{Clipboard, Kind};
use iced::advanced::widget::operation::Outcome;
use iced::advanced::{Renderer as _, graphics, mouse, renderer, subscription};
use iced::futures::{StreamExt, channel::mpsc};
use iced::{Event, Executor, Point, Program, Size, event, theme, window};
use iced_runtime::futures::Runtime;
use iced_runtime::user_interface::{Cache, State, UserInterface};
use iced_runtime::{Action, clipboard, image, system, task, window as asked};
use std::time::{Duration, Instant};

/// How long one picture of an animation stands, at the least.
const FRAME: Duration = Duration::from_millis(16);
/// Images are read in the background, large ones in two steps, and each picture takes what is there.
/// A shot is therefore drawn this often, with a pause before each time but the first.
const PASSES: usize = 3;
const PAUSE: Duration = Duration::from_millis(150);
/// It is drawn more often while a shader is still being made, for so long at the most.
const LATEST: Duration = Duration::from_secs(12);

pub fn wanted() -> bool {
    std::env::var_os("POLARIS_SHOT").is_some() && std::env::var_os("POLARIS_SHOT_NO_WINDOW").is_some()
}

#[derive(Default)]
struct Copied(Option<String>);

impl Clipboard for Copied {
    fn read(&self, kind: Kind) -> Option<String> {
        self.0.clone().filter(|_| kind == Kind::Standard)
    }
    fn write(&mut self, kind: Kind, contents: String) {
        if kind != Kind::Standard {
            return;
        }
        if let Some(mut file) = std::env::var_os("POLARIS_SHOT") {
            file.push(".copied");
            let _ = std::fs::write(file, &contents);
        }
        self.0 = Some(contents);
    }
}

/// What the window would show now.
fn picture<P: Program>(program: &P, state: &P::State, id: window::Id, ui: &mut UserInterface<'_, P::Message, P::Theme, P::Renderer>, renderer: &mut P::Renderer, size: Size) -> window::Screenshot {
    let look = program.theme(state, id).unwrap_or_else(|| theme::Base::default(theme::Mode::None));
    let style = program.style(state, &look);
    let scale = program.scale_factor(state, id);
    let pixels = Size::new((size.width * scale).round() as u32, (size.height * scale).round() as u32);
    ui.draw(renderer, &look, &renderer::Style { text_color: style.text_color }, mouse::Cursor::Unavailable);
    let drawn = renderer::Headless::screenshot(renderer, pixels, scale, style.background_color);
    window::Screenshot::new(drawn, pixels, scale)
}

pub fn run<P: Program + 'static>(program: P) -> iced::Result {
    let settings = program.settings();
    let mut size = program.window().unwrap_or_default().size;
    let (sender, mut actions) = mpsc::unbounded();
    let mut runtime = Runtime::new(P::Executor::new().map_err(iced::Error::ExecutorCreationFailed)?, sender);
    let load = |font| graphics::text::font_system().write().expect("the fonts are not in use").load_font(font);
    settings.fonts.into_iter().for_each(load);
    let backend = std::env::var("ICED_BACKEND").ok();
    let made = <P::Renderer as renderer::Headless>::new(settings.default_font, settings.default_text_size, backend.as_deref());
    let mut renderer = runtime.block_on(made).expect("something can draw without a window");

    let id = window::Id::unique();
    let (mut state, first) = runtime.enter(|| program.boot());
    // The first picture has the renderer read every font of the system, which takes seconds where
    // files open slowly. A window is through with that before anyone can click in it; here it comes
    // before the clocks of the script and of the shot start.
    let mut ui = UserInterface::build(program.view(&state, id), size, Cache::new(), &mut renderer);
    picture(&program, &state, id, &mut ui, &mut renderer, size);
    let mut cache = ui.into_cache();
    if let Some(stream) = task::into_stream(first) {
        runtime.run(stream);
    }
    let listen = |runtime: &mut Runtime<_, _, _>, state: &P::State| {
        let wanted = runtime.enter(|| program.subscription(state).map(Action::Output));
        runtime.track(subscription::into_recipes(wanted));
    };
    listen(&mut runtime, &state);

    // Where the pointer is, only the script knows (`shot::puppet`).
    let cursor = mouse::Cursor::Unavailable;
    let mut copied = Copied::default();
    let mut events = vec![Event::Window(window::Event::Opened { position: None, size }), Event::Window(window::Event::Focused)];
    let mut frame = Some(Instant::now());
    let mut leaving = false;
    while !leaving {
        // The interface stays until something changes what it shows.
        let mut messages = Vec::new();
        let mut outdated = false;
        let mut ui = UserInterface::build(program.view(&state, id), size, cache, &mut renderer);
        while messages.is_empty() && !outdated && !leaving {
            let mut next = match frame {
                _ if !events.is_empty() => None,
                Some(at) => runtime.block_on(async { tokio::time::timeout_at(at.into(), actions.next()).await.ok().flatten() }),
                None => runtime.block_on(actions.next()),
            };
            while let Some(action) = next.take().or_else(|| actions.try_recv().ok()) {
                match action {
                    Action::Output(message) => messages.push(message),
                    Action::LoadFont { bytes, channel } => {
                        load(bytes);
                        let _ = channel.send(Ok(()));
                    }
                    Action::Widget(operation) => {
                        let mut left = Some(operation);
                        while let Some(mut operation) = left.take() {
                            ui.operate(&renderer, operation.as_mut());
                            if let Outcome::Chain(more) = operation.finish() {
                                left = Some(more);
                            }
                        }
                        frame = Some(Instant::now());
                    }
                    Action::Clipboard(clipboard::Action::Read { target, channel }) => {
                        let _ = channel.send(copied.read(target));
                    }
                    Action::Clipboard(clipboard::Action::Write { target, contents }) => copied.write(target, contents),
                    Action::Image(image::Action::Allocate(handle, channel)) => renderer.allocate_image(&handle, move |done| {
                        let _ = channel.send(done);
                    }),
                    Action::System(system::Action::GetTheme(channel)) => {
                        let _ = channel.send(theme::Mode::None);
                    }
                    Action::System(_) => {}
                    Action::Reload => outdated = true,
                    Action::Exit | Action::Window(asked::Action::Close(_)) => leaving = true,
                    Action::Window(asked::Action::Open(new, _, channel)) => {
                        let _ = channel.send(new);
                    }
                    Action::Window(asked::Action::GetOldest(channel) | asked::Action::GetLatest(channel)) => {
                        let _ = channel.send(Some(id));
                    }
                    Action::Window(asked::Action::GetSize(_, channel)) => {
                        let _ = channel.send(size);
                    }
                    Action::Window(asked::Action::Resize(_, to)) => {
                        size = to;
                        outdated = true;
                        events.push(Event::Window(window::Event::Resized(to)));
                    }
                    Action::Window(asked::Action::GetMaximized(_, channel)) => {
                        let _ = channel.send(false);
                    }
                    Action::Window(asked::Action::GetMinimized(_, channel)) => {
                        let _ = channel.send(Some(false));
                    }
                    Action::Window(asked::Action::GetPosition(_, channel)) => {
                        let _ = channel.send(Some(Point::ORIGIN));
                    }
                    Action::Window(asked::Action::GetScaleFactor(_, channel)) => {
                        let _ = channel.send(1.0);
                    }
                    Action::Window(asked::Action::GetMode(_, channel)) => {
                        let _ = channel.send(window::Mode::Windowed);
                    }
                    Action::Window(asked::Action::Screenshot(_, channel)) => {
                        let mut shot = picture(&program, &state, id, &mut ui, &mut renderer, size);
                        let (began, mut left) = (Instant::now(), PASSES - 1);
                        while left > 0 {
                            std::thread::sleep(PAUSE);
                            if !crate::later::at_work() || began.elapsed() > LATEST {
                                left -= 1;
                            }
                            shot = picture(&program, &state, id, &mut ui, &mut renderer, size);
                        }
                        let _ = channel.send(shot);
                    }
                    Action::Window(asked::Action::RedrawAll | asked::Action::RelayoutAll) => frame = Some(Instant::now()),
                    // The rest moves or marks a window on a screen.
                    Action::Window(_) => {}
                }
            }
            if !events.is_empty() && !outdated {
                let (_, heard) = ui.update(&events, cursor, &mut renderer, &mut copied, &mut messages);
                for (event, status) in events.drain(..).zip(heard) {
                    runtime.broadcast(subscription::Event::Interaction { window: id, event, status });
                }
                frame = Some(Instant::now());
            }
            let now = Instant::now();
            if messages.is_empty() && !outdated && frame.is_some_and(|at| at <= now) {
                let redraw = Event::Window(window::Event::RedrawRequested(now));
                let (after, _) = ui.update(std::slice::from_ref(&redraw), cursor, &mut renderer, &mut copied, &mut messages);
                frame = match after {
                    State::Outdated => {
                        outdated = true;
                        Some(now)
                    }
                    State::Updated { redraw_request: window::RedrawRequest::NextFrame, .. } => Some(now + FRAME),
                    State::Updated { redraw_request: window::RedrawRequest::At(at), .. } => Some(at.max(now + FRAME)),
                    State::Updated { redraw_request: window::RedrawRequest::Wait, .. } => None,
                };
                runtime.broadcast(subscription::Event::Interaction { window: id, event: redraw, status: event::Status::Ignored });
            }
        }
        cache = ui.into_cache();
        if messages.is_empty() {
            continue;
        }
        for message in messages {
            let wanted = runtime.enter(|| program.update(&mut state, message));
            if let Some(stream) = task::into_stream(wanted) {
                runtime.run(stream);
            }
        }
        listen(&mut runtime, &state);
        frame = Some(Instant::now());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    /// The app itself, from its start to its end: it opens on a new computer, hears the script's
    /// pointer, and what it draws is a picture and not an empty window.
    #[test]
    fn the_app_runs_and_draws_without_a_window() {
        let dir = std::env::temp_dir().join(format!("polaris-no-window-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let shot = dir.join("shot.rgba");
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "headless::tests::alone", "--ignored", "--nocapture"])
            .env("POLARIS_HOME", dir.join("polaris"))
            .env("POLARIS_NO_DESKTOP_ENTRY", "1")
            .env("POLARIS_SHOT", &shot)
            .env("POLARIS_SHOT_NO_WINDOW", "1")
            .env("POLARIS_SHOT_SIZE", "900x600")
            .env("POLARIS_SHOT_TRACE", "1")
            .env("POLARIS_SHOT_ACTS", "wait:200 click:450,300 key:escape")
            // The same on every machine, with a graphics card and without one.
            .env("ICED_BACKEND", "tiny-skia")
            .envs(["HOME", "USERPROFILE", "XDG_CONFIG_HOME", "APPDATA", "LOCALAPPDATA"].map(|k| (k, dir.join("home"))))
            .env("PATH", dir.join("home"))
            .output()
            .unwrap();
        let said = format!("{}\n{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
        assert!(run.status.success() && said.contains("1 passed"), "{said}");
        assert!(said.contains("act 5 of 5"), "{said}");
        let drawn = std::fs::read(&shot).unwrap();
        let start = drawn.iter().position(|b| *b == b'\n').unwrap() + 1;
        assert_eq!(&drawn[..start], b"900 600\n");
        let colors: std::collections::HashSet<_> = drawn[start..].chunks(4).collect();
        assert!(colors.len() > 100, "{} colors", colors.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[ignore = "the_app_runs_and_draws_without_a_window runs it, as a process of its own"]
    #[test]
    fn alone() {
        // By itself it would open the app of whoever runs the tests.
        if super::wanted() {
            crate::app::run().unwrap();
        }
    }
}
