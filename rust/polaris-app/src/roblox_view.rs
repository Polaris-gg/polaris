//! "Edit in Roblox Studio": the guide that opens with such a project and says how to connect
//! Studio, step by step, with a check that asks Studio's own MCP server whether it worked
//! (`polaris_core::roblox`). The project's menu and its empty threads open it again.

use crate::app::{App, Msg};
use crate::icons::icon;
use crate::theme::Tokens;
use crate::uifont::{self, text};
use crate::ui;
use crate::view::{El, solid, surface};
use iced::widget::{Column, Row, column, container, mouse_area, row, space, stack};
use iced::{Alignment, Color, Length, Task};
use polaris_core::roblox::{self, Server};

#[derive(Clone, Debug, PartialEq)]
pub enum Check {
    Running,
    /// The places open in the Studios that are connected, or why the server gave no answer.
    Done(Result<Vec<String>, String>),
}

/// The open guide.
#[derive(Clone, Debug)]
pub struct Guide {
    project: String,
    server: Option<Server>,
    check: Option<Check>,
    /// Counts the checks, so that an answer to an earlier one is passed over.
    run: u64,
}

#[derive(Clone, Debug)]
pub enum RobloxMsg {
    /// The guide of this project.
    Open(String),
    Close,
    Check,
    Checked(u64, Result<Vec<String>, String>),
}

/// What the check found, in words, and whether that is a connection.
fn verdict(server: bool, check: Option<&Check>) -> (bool, String) {
    match check {
        _ if !server => (false, "Roblox Studio was not found on this computer. Do step 1, then check again.".into()),
        None => (false, String::new()),
        Some(Check::Running) => (false, "Asking Roblox Studio…".into()),
        Some(Check::Done(Ok(places))) if places.is_empty() => (false, "The MCP server works, but no Studio is connected to it. Open Studio and do step 2, then check again.".into()),
        Some(Check::Done(Ok(places))) => (true, format!("Connected: {}. You can start chatting.", places.join(", "))),
        Some(Check::Done(Err(e))) => (false, format!("{e}. Restart Studio and check again.")),
    }
}

impl App {
    pub fn roblox_update(&mut self, msg: RobloxMsg) -> Task<Msg> {
        match msg {
            RobloxMsg::Open(project) => {
                (self.menu, self.popup) = (None, None);
                let run = self.roblox.as_ref().map_or(0, |g| g.run);
                self.roblox = Some(Guide { project, server: None, check: None, run });
                return self.roblox_check();
            }
            RobloxMsg::Close => self.roblox = None,
            RobloxMsg::Check => return self.roblox_check(),
            RobloxMsg::Checked(run, found) => {
                if let Some(g) = self.roblox.as_mut().filter(|g| g.run == run) {
                    g.check = Some(Check::Done(found));
                }
            }
        }
        Task::none()
    }

    fn roblox_check(&mut self) -> Task<Msg> {
        let Some(g) = &mut self.roblox else { return Task::none() };
        // A number of its own over all guides: one may be closed and opened during a check.
        self.roblox_runs += 1;
        g.run = self.roblox_runs;
        g.server = roblox::server();
        let Some(server) = g.server.clone() else {
            g.check = None;
            return Task::none();
        };
        g.check = Some(Check::Running);
        let run = g.run;
        Task::perform(roblox::check(server), move |found| Msg::Roblox(RobloxMsg::Checked(run, found)))
    }

    pub fn roblox_overlay<'a>(&'a self, t: Tokens, g: &'a Guide) -> El<'a> {
        let close = || Msg::Roblox(RobloxMsg::Close);
        let linux = cfg!(target_os = "linux");
        let found = g.server.is_some();
        let (connected, says) = verdict(found, g.check.as_ref());
        let link = |label: &'static str, url: &str| -> El<'a> { ui::btn(label).small().on(Msg::LinkClicked(url.to_owned())).el(t) };

        let mark = |n: usize, done: bool| -> El<'a> {
            let (bg, ink) = if done { (t.primary, t.primary_foreground) } else { (t.muted, t.muted_foreground) };
            let face: El<'a> = if done { icon("check", t.s(12.0), ink).into() } else { text(n.to_string()).size(t.s(12.0)).font(uifont::medium()).color(ink).into() };
            container(face).center(t.s(24.0)).style(move |_| surface(bg, Color::TRANSPARENT, 99.0)).into()
        };
        let step = |n: usize, done: bool, title: &'a str, note: String, more: Vec<El<'a>>| -> El<'a> {
            let mut words = column![
                container(text(title).size(t.s(14.0)).font(uifont::medium()).color(t.foreground)).center_y(t.s(24.0)),
                text(note).size(t.s(13.0)).line_height(1.45).color(t.muted_foreground),
            ]
            .spacing(2)
            .width(Length::Fill);
            if !more.is_empty() {
                words = words.push(container(Row::with_children(more).spacing(8).wrap()).padding([6, 0]));
            }
            row![mark(n, done), words].spacing(12).into()
        };

        let install = if linux {
            step(1, found, "Install Roblox Studio with Vinegar", "Roblox has no Studio for Linux; Vinegar runs it. Open Studio through Vinegar once and sign in.".into(), if found { vec![] } else { vec![link("Get Vinegar", roblox::VINEGAR_URL)] })
        } else {
            step(1, found, "Install Roblox Studio", "Use the newest version, open it once and sign in.".into(), if found { vec![] } else { vec![link("Get Studio", roblox::STUDIO_URL)] })
        };
        let enable = step(2, connected, "Turn on Studio's MCP server", "In Studio, open Assistant, click … and then Manage MCP Servers, and turn on “Enable Studio as MCP server”. Leave Studio open.".into(), vec![]);
        let mut others = "Claude Code needs nothing: Polaris connects it in this project. Any other agent has to be told of the server once".to_owned();
        others += match (linux, g.server.is_some()) {
            (true, true) => ":",
            (true, false) => "; do step 1 first to get the command.",
            (false, true) => ", with Quick connect on the same page in Studio or with one of these:",
            (false, false) => ", with Quick connect on the same page in Studio.",
        };
        let copy = |label: &'static str, words: String| {
            let done = self.copied.as_deref() == Some(words.as_str());
            ui::btn(if done { "Copied" } else { label }).icon(if done { "check" } else { "copy" }).small().on(Msg::CopyText(words)).el(t)
        };
        let copies = match &g.server {
            Some(s) => vec![
                copy("Copy command for Codex", s.waiting().codex_command()),
                copy("Copy JSON for others", s.waiting().json()),
            ],
            None => vec![],
        };
        let agents = step(3, connected, "Connect your agent", others, copies);
        let busy = g.check == Some(Check::Running);
        let again = ui::btn(if busy { "Checking…" } else { "Check again" }).icon("refresh-cw").small().on_maybe((!busy).then_some(Msg::Roblox(RobloxMsg::Check))).el(t);
        let check = step(4, connected, "Check the connection", says, vec![again]);

        let mut steps: Column<'a, Msg> = column![install, enable, agents, check].spacing(14).width(Length::Fill);
        if self.project(&g.project).is_some_and(|p| p.isolated) {
            let off = ui::btn("Turn isolation off").small().on(Msg::Isolate(g.project.clone(), false)).el(t);
            let warn = row![icon("shield", t.s(14.0), t.warning_text), text("This project is isolated, so its agents cannot reach Studio.").size(t.s(13.0)).color(t.foreground).width(Length::Fill), off].spacing(10).align_y(Alignment::Center);
            steps = steps.push(container(warn).padding(10).style(move |_| surface(t.accent, t.warning, 10.0)));
        }
        let mut care = column![text("An agent connected to Studio can read and change every place you can open there, not only the one on screen.").size(t.s(12.0)).line_height(1.45).color(t.muted_foreground)].spacing(6);
        if linux {
            care = care.push(text("On Linux, Polaris starts Studio's server with the launcher from roblox-mcp-on-vinegar by Jecobe (MIT).").size(t.s(12.0)).line_height(1.45).color(t.muted_foreground));
        }

        let head = row![
            icon("box", t.s(16.0), t.primary_text),
            text("Connect Roblox Studio").size(t.s(17.0)).font(uifont::semibold()).color(t.foreground),
            space::horizontal(),
            ui::icon_btn_small(t, "x", "Close", close()),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let mut foot = row![link("Roblox's guide", roblox::DOCS)].spacing(8).align_y(Alignment::Center);
        if linux {
            foot = foot.push(link("About the launcher", roblox::LAUNCHER_URL));
        }
        let foot = foot.push(space::horizontal()).push(ui::btn(if connected { "Start chatting" } else { "Done" }).primary().on(close()).el(t));
        let middle = crate::view::smooth_fit(t, container(column![steps, ui::line(t), care].spacing(14)).padding(iced::Padding { right: 8.0, ..iced::Padding::ZERO }), 71);
        let height = (self.window.height - 40.0).max(240.0);
        let body = column![head, container(middle).max_height(height - t.s(130.0)), foot].spacing(16);
        let width = t.s(560.0).min(self.window.width - 32.0).max(300.0);
        let card = container(body).padding(20).width(width).max_height(height).style(ui::dialog_style(t));
        let card = crate::winter::frost(card, ui::DIALOG_RADIUS);
        let backdrop = mouse_area(container(space()).width(Length::Fill).height(Length::Fill)).on_press(close());
        stack![backdrop, container(crate::anim::reveal(solid(card), t.card, ui::DIALOG_RADIUS).pop()).center(Length::Fill)].into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_says_what_is_missing() {
        assert!(verdict(false, None).1.contains("step 1"));
        assert!(verdict(true, Some(&Check::Done(Ok(vec![])))).1.contains("step 2"), "the server alone is no connection");
        assert_eq!(verdict(true, Some(&Check::Done(Ok(vec!["Obby".into()])))), (true, "Connected: Obby. You can start chatting.".into()));
        assert!(!verdict(true, Some(&Check::Running)).0 && !verdict(true, Some(&Check::Done(Err("It stopped".into())))).0);
    }
}
