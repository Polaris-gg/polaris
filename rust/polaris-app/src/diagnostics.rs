//! Settings → Diagnostics (`DiagnosticsSettings.tsx`): what Polaris runs at the moment, and what a
//! report of a fault should say about this copy and this computer.

use crate::app::{App, Msg, Page, Section};
use crate::chat::mini;
use crate::settings_view::{copy_button, small_button};
use crate::theme::Tokens;
use crate::ui::{self, Position};
use crate::uifont::{self, text};
use crate::view::El;
use iced::widget::{Column, canvas, column, container, row};
use iced::{Alignment, Length, Padding, Rectangle, Task, mouse};
use polaris_core::processes::{self, Known, Process};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// The list is read again this often while the page is open.
const BEAT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub enum DiagMsg {
    /// The page opens.
    Look,
    Seen(Vec<Process>),
    System(String),
    /// The button of one of them, or of none any more.
    Ask(Option<u32>),
    End(u32, u64),
    Ended(Result<(), String>),
}

#[derive(Default)]
pub struct Diagnostics {
    all: Vec<Process>,
    /// How much of a processor each used since the look before.
    shares: HashMap<u32, f32>,
    seen: Option<Instant>,
    looking: bool,
    /// Which one waits for the second press on its button.
    asked: Option<u32>,
    /// The system by its name and version.
    system: Option<String>,
}

/// How much of a processor each process used in the `secs` between two looks: 1 is a whole one.
fn shares(before: &[Process], now: &[Process], secs: f32) -> HashMap<u32, f32> {
    let used = |p: &Process| {
        let then = before.iter().find(|b| b.id == p.id && b.known.began == p.known.began)?;
        Some((p.id, p.known.time.saturating_sub(then.known.time).as_secs_f32() / secs.max(0.1)))
    };
    now.iter().filter_map(used).collect()
}

/// What a process is for, where its name or its command tells.
fn kind(p: &Process) -> &'static str {
    const AGENTS: [&str; 7] = ["claude", "codex", "opencode", "cursor-agent", "grok", "agy", "pi"];
    const SHELLS: [&str; 8] = ["pwsh", "powershell", "cmd", "bash", "zsh", "fish", "sh", "nu"];
    let Known { name, command, .. } = &p.known;
    let name = name.to_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    // An agent from npm is a script that Node runs, on Windows by way of `cmd` and its options.
    let script = command.to_lowercase();
    let runs = |agent: &str| name == agent || script.split([' ', '"']).filter(|word| !word.is_empty()).take(8).any(|word| word.rsplit(['/', '\\']).next().is_some_and(|file| file.split('.').next() == Some(agent)));
    match p.depth {
        0 => "Polaris",
        _ if command.contains("--remote-debugging-pipe") || command.contains("--type=") => "Browser",
        _ if AGENTS.into_iter().any(runs) => "Agent",
        1 if SHELLS.contains(&name) => "Terminal",
        _ => "",
    }
}

/// Whether the window is drawn through the graphics driver (1) or on the processor (2). Known once
/// this has been drawn.
static DRAWN: AtomicU8 = AtomicU8::new(0);

struct Drawn;

impl canvas::Program<Msg> for Drawn {
    type State = ();

    fn draw(&self, _: &(), renderer: &iced::Renderer, _: &iced::Theme, _: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        DRAWN.store(if matches!(renderer, iced::Renderer::Primary(_)) { 1 } else { 2 }, Ordering::Relaxed);
        vec![]
    }
}

impl App {
    pub(crate) fn diag_update(&mut self, msg: DiagMsg) -> Task<Msg> {
        let state = &mut self.diagnostics;
        match msg {
            DiagMsg::Look => {
                state.asked = None;
                let name = state.system.is_none().then(|| Task::perform(async { tokio::task::spawn_blocking(polaris_core::platform::system_name).await.unwrap_or_default() }, |name| Msg::Diag(DiagMsg::System(name))));
                return Task::batch([self.diag_look(Duration::ZERO), name.unwrap_or_else(Task::none)]);
            }
            DiagMsg::Seen(all) => {
                // How much each takes shows soon after the first look.
                let next = if state.seen.is_some() { BEAT } else { Duration::from_millis(500) };
                state.shares = state.seen.map(|at| shares(&state.all, &all, at.elapsed().as_secs_f32())).unwrap_or_default();
                (state.all, state.seen, state.looking) = (all, Some(Instant::now()), false);
                return self.diag_look(next);
            }
            DiagMsg::System(name) => state.system = Some(name).filter(|name| !name.is_empty()),
            DiagMsg::Ask(which) => state.asked = which,
            DiagMsg::End(id, began) => {
                state.asked = None;
                let end = async move { tokio::task::spawn_blocking(move || processes::end(std::process::id(), id, began)).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:#}")) };
                return Task::perform(end, |done| Msg::Diag(DiagMsg::Ended(done)));
            }
            DiagMsg::Ended(Ok(())) => {}
            DiagMsg::Ended(Err(why)) => self.failed("The process was not ended", why),
        }
        Task::none()
    }

    /// Reads the list while the page is open.
    fn diag_look(&mut self, after: Duration) -> Task<Msg> {
        if self.page != Page::Settings(Section::Diagnostics) {
            self.diagnostics = Diagnostics { system: self.diagnostics.system.take(), looking: self.diagnostics.looking, ..Diagnostics::default() };
            return Task::none();
        }
        if std::mem::replace(&mut self.diagnostics.looking, true) {
            return Task::none();
        }
        let look = async move {
            tokio::time::sleep(after).await;
            tokio::task::spawn_blocking(|| processes::below(std::process::id())).await.unwrap_or_default()
        };
        Task::perform(look, |all| Msg::Diag(DiagMsg::Seen(all)))
    }

    /// What a report should say. No names of the user's are in it.
    fn facts(&self) -> Vec<(&'static str, String)> {
        let build = polaris_core::update::this_build();
        let commit = build.commit.map_or("commit unknown".into(), |c| format!("commit {}", &c[..c.len().min(9)]));
        let state = &self.store.state;
        let kept = std::fs::metadata(polaris_core::store::home_dir().join("rust-state.json")).map(|m| polaris_core::attachment::size_words(m.len())).unwrap_or_default();
        let drawn = match DRAWN.load(Ordering::Relaxed) {
            0 => "Unknown",
            1 => "Through the graphics driver (wgpu)",
            _ => "On the processor (tiny-skia)",
        };
        vec![
            ("Polaris", format!("Version {} · {commit}", env!("CARGO_PKG_VERSION"))),
            ("System", format!("{} · {}", self.diagnostics.system.as_deref().unwrap_or(std::env::consts::OS), std::env::consts::ARCH)),
            ("Window", format!("{} × {} at {:.0} %", self.window.width.round(), self.window.height.round(), crate::bot::scale() * 100.0)),
            ("Drawn", drawn.into()),
            ("Kept", format!("{} threads in {} projects, {kept}", state.threads.len(), state.projects.len())),
        ]
    }

    pub(crate) fn diagnostics_page(&self, t: Tokens) -> Column<'_, Msg> {
        let state = &self.diagnostics;
        let quiet = |words: String| text(words).size(t.s(12.0)).color(t.muted_foreground);
        let memory = |bytes: u64| if bytes < 1 << 30 { format!("{:.0} MB", bytes as f64 / f64::from(1 << 20)) } else { format!("{:.1} GB", bytes as f64 / f64::from(1 << 30)) };
        let part = |share: f32| format!("{:.0} %", share * 100.0);
        let known = !state.shares.is_empty();
        let sum = if state.all.is_empty() {
            "Looking…".to_owned()
        } else {
            let count = if state.all.len() == 1 { "1 process".to_owned() } else { format!("{} processes", state.all.len()) };
            let used = if known { format!(" · {} CPU", part(state.shares.values().sum())) } else { String::new() };
            format!("{count}{used} · {}", memory(state.all.iter().map(|p| p.known.memory).sum()))
        };

        let head = cells(t, quiet("Name".into()).into(), ["CPU", "Memory", "PID"].map(|word| quiet(word.into())), None);
        let rows = state.all.iter().map(|p| {
            let name = row![text(&p.known.name).size(t.s(13.0)).font(uifont::medium()).color(t.foreground), quiet(kind(p).into())].spacing(8).align_y(Alignment::Center);
            let name = container(ui::tip(t, name, crate::view::clip_chars(&p.known.command, 300), None, Position::Bottom)).padding(Padding { left: t.s(16.0) * p.depth.min(8) as f32, ..Padding::ZERO });
            let share = state.shares.get(&p.id).map_or("–".into(), |share| part(*share));
            let button: Option<El<'_>> = match p.depth {
                0 => None,
                _ if state.asked == Some(p.id) => Some(row![small_button(t, "Cancel", Msg::Diag(DiagMsg::Ask(None)), false), small_button(t, "End it", Msg::Diag(DiagMsg::End(p.id, p.known.began)), true)].spacing(6).into()),
                _ => Some(mini(t, "x", "End this process", t.muted_foreground, Msg::Diag(DiagMsg::Ask(Some(p.id))))),
            };
            cells(t, name.into(), [share, memory(p.known.memory), p.id.to_string()].map(quiet), button)
        });
        let table = ui::rows(t, std::iter::once(head).chain(rows));

        let facts = self.facts();
        let words = facts.iter().map(|(name, what)| format!("- {name}: {what}")).collect::<Vec<_>>().join("\n");
        let about = facts.into_iter().map(|(name, what)| {
            let line = row![text(name).size(t.s(13.0)).font(uifont::medium()).color(t.foreground).width(Length::Fill), quiet(what)].spacing(16).align_y(Alignment::Center);
            container(line).padding([0, 16]).center_y(t.s(36.0)).width(Length::Fill).into()
        });
        let probe = canvas(Drawn).width(1).height(1);
        column![
            ui::group(t, "Running now", Some(quiet(sum).into()), table),
            ui::group(t, "About this copy", Some(copy_button(t, "Copy", words, self.copied.as_deref())), column![ui::rows(t, about), probe]),
        ]
    }
}

/// A line of the table: the name takes the room that the others leave.
fn cells<'a>(t: Tokens, name: El<'a>, rest: [iced::widget::Text<'a>; 3], button: Option<El<'a>>) -> El<'a> {
    let asks = button.is_some();
    let mut line = row![container(name).width(Length::Fill).clip(true)].spacing(12).align_y(Alignment::Center);
    for cell in rest {
        line = line.push(cell.width(t.s(64.0)).align_x(Alignment::End));
    }
    let end = container(button.unwrap_or_else(|| iced::widget::space().width(1).into())).align_right(if asks { Length::Shrink } else { Length::Fixed(t.s(24.0)) });
    container(line.push(end)).padding([0, 16]).center_y(t.s(36.0)).width(Length::Fill).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(id: u32, depth: usize, name: &str, command: &str) -> Process {
        Process { id, depth, known: Known { name: name.into(), command: command.into(), began: 1, time: Duration::from_secs(id.into()), memory: 0 } }
    }

    #[test]
    fn what_a_process_is_for_shows_by_its_name() {
        let of = |depth, name, command| kind(&process(1, depth, name, command));
        assert_eq!(of(0, "polaris.exe", "polaris"), "Polaris");
        assert_eq!(of(1, "claude.exe", r"C:\Users\ann\.local\bin\claude.exe --print"), "Agent");
        assert_eq!(of(2, "node", "node /usr/lib/node_modules/.bin/codex app-server"), "Agent");
        assert_eq!(of(1, "node.exe", r#""C:\Program Files\nodejs\node.exe" C:\npm\opencode.js acp"#), "Agent");
        assert_eq!(of(1, "cmd.exe", r#"C:\WINDOWS\system32\cmd.exe /e:ON /v:OFF /d /c ""C:\npm\claude.cmd" --print""#), "Agent");
        assert_eq!([of(1, "bash", "bash"), of(2, "bash", "bash -c ls")], ["Terminal", ""]);
        assert_eq!(of(1, "chrome.exe", "chrome.exe --headless=new --remote-debugging-pipe"), "Browser");
        assert_eq!(of(1, "ping", "ping -n 60 pier"), "");
    }

    #[test]
    fn the_share_is_what_was_used_between_two_looks() {
        let then = [process(1, 0, "a", ""), process(2, 1, "b", "")];
        let mut now = then.clone();
        now[0].known.time += Duration::from_secs(1);
        // Another process with the number of one that has ended.
        now[1].known.began = 9;
        let shares = shares(&then, &now, 2.0);
        assert_eq!((shares.get(&1), shares.get(&2)), (Some(&0.5), None));
    }
}
