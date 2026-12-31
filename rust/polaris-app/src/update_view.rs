//! Settings → Updates: take the next ready-made Polaris ([`ready`]), or check GitHub for what
//! is new, pick open pull requests to bring along, build it here and restart.

pub mod ready;

use crate::app::*;
use crate::settings_view::{card, setting_row, small_button, sw};
use crate::theme::Tokens;
use crate::uifont::text;
use crate::view::El;
use iced::widget::{Column, column, container, row, space};
use iced::{Alignment, Length, Task};
use polaris_core::update::{self, Check, Fits, Pull};
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;

/// Output lines kept on the card.
const TAIL: usize = 14;

#[derive(Debug, Clone)]
pub enum UpdMsg {
    Check,
    Checked(Result<Check, String>),
    /// Bring an open pull request along, or not.
    Pick(u64, bool),
    /// Which of them go together, for the picks of that number.
    Fits(u64, Result<Fits, String>),
    /// Asks before building (it takes minutes and replaces the program).
    Ask,
    Cancel,
    Run,
    Line(String),
    Finished(Result<PathBuf, String>),
    Restart(PathBuf),
    Ready(ready::ReadyMsg),
}

#[derive(Default)]
pub struct Updater {
    /// The builds that lie ready on GitHub.
    pub packages: ready::Packages,
    /// Why it could not start again just now.
    stuck: Option<String>,
    pub checking: bool,
    pub check: Option<Result<Check, String>>,
    pub picked: BTreeSet<u64>,
    /// `None` while it is worked out.
    pub fits: Option<Result<Fits, String>>,
    /// Counts the picks: an answer to earlier ones comes too late.
    asked: u64,
    pub asking: bool,
    pub running: bool,
    pub lines: VecDeque<String>,
    pub done: Option<Result<PathBuf, String>>,
}

impl Updater {
    pub fn new() -> Self {
        Self { packages: ready::Packages::new(), ..Self::default() }
    }

    fn checked(&self) -> Option<&Check> {
        self.check.as_ref()?.as_ref().ok()
    }

    fn fit(&mut self) -> Task<Msg> {
        let Some((latest, pulls)) = self.checked().map(|c| (c.latest.clone(), c.open().to_vec())) else { return Task::none() };
        self.asked += 1;
        self.fits = None;
        let (n, picked) = (self.asked, self.picked.clone());
        Task::perform(async move { update::fits(latest, pulls, picked).await.map_err(|e| format!("{e:#}")) }, move |r| Msg::Update(UpdMsg::Fits(n, r)))
    }

    /// The picked pull requests, or `None` while they cannot be built together.
    fn wanted(&self) -> Option<Vec<Pull>> {
        let picked: Vec<Pull> = self.checked()?.open().iter().filter(|p| self.picked.contains(&p.number)).cloned().collect();
        // Without any there is nothing to go wrong.
        let fit = picked.is_empty() || matches!(&self.fits, Some(Ok(f)) if picked.iter().all(|p| !f.blocked.contains_key(&p.number)));
        fit.then_some(picked)
    }
}

fn short(c: &str) -> &str {
    &c[..c.len().min(8)]
}

/// What runs here.
fn version() -> String {
    let build = update::this_build();
    let mut version = match &build.commit {
        Some(c) => format!("Version {} · commit {}", env!("CARGO_PKG_VERSION"), short(c)),
        None => format!("Version {} · commit unknown", env!("CARGO_PKG_VERSION")),
    };
    if !build.pulls.is_empty() {
        version.push_str(&format!(" · with {}", update::numbers(build.pulls.iter().map(|p| p.0))));
    }
    version
}

impl App {
    pub fn update_update(&mut self, msg: UpdMsg) -> Task<Msg> {
        let u = &mut self.updater;
        match msg {
            UpdMsg::Check => {
                if u.checking || u.running {
                    return Task::none();
                }
                u.checking = true;
                return Task::perform(async { update::check().await.map_err(|e| format!("{e:#}")) }, |r| Msg::Update(UpdMsg::Checked(r)));
            }
            UpdMsg::Checked(r) => {
                (u.checking, u.asking, u.check) = (false, false, Some(r));
                // What this build has stays, unless it is switched off.
                u.picked = u.checked().map(|c| c.open().iter().map(|p| p.number).filter(|n| c.included.iter().any(|(i, _)| i == n)).collect()).unwrap_or_default();
                return u.fit();
            }
            UpdMsg::Pick(number, on) => {
                if u.running {
                    return Task::none();
                }
                if on {
                    u.picked.insert(number);
                } else {
                    u.picked.remove(&number);
                }
                (u.asking, u.done) = (false, None);
                return u.fit();
            }
            UpdMsg::Fits(n, r) => {
                if n == u.asked {
                    u.fits = Some(r);
                }
            }
            UpdMsg::Ask => u.asking = u.wanted().is_some(),
            UpdMsg::Cancel => u.asking = false,
            UpdMsg::Run => {
                if u.running {
                    return Task::none();
                }
                let Some(pulls) = u.wanted() else { return Task::none() };
                (u.asking, u.running, u.done) = (false, true, None);
                u.lines.clear();
                let stream = iced::stream::channel(64, async move |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
                    use iced::futures::{SinkExt, future};
                    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
                    let mut lines = out.clone();
                    let forward = async move {
                        while let Some(l) = rx.recv().await {
                            let _ = lines.send(Msg::Update(UpdMsg::Line(l))).await;
                        }
                    };
                    let (result, ()) = future::join(update::install(pulls, tx), forward).await;
                    let _ = out.send(Msg::Update(UpdMsg::Finished(result.map_err(|e| format!("{e:#}"))))).await;
                });
                return Task::run(stream, |m| m);
            }
            UpdMsg::Line(l) => {
                u.lines.push_back(l);
                while u.lines.len() > TAIL {
                    u.lines.pop_front();
                }
            }
            UpdMsg::Finished(r) => (u.running, u.done) = (false, Some(r)),
            UpdMsg::Restart(exe) => {
                // One that waits for what it started is not done either. Anything else that was left
                // running, a dev server say, ends with Polaris, and its agent is told.
                self.updater.stuck = if !self.running.is_empty() || self.resting.keys().any(|id| self.awaits(id)) {
                    Some("An agent is still working. Restart when it has finished.".into())
                } else if self.studio.unsaved() > 0 {
                    Some("A skill has changes that are not saved. Save it first, or revert it.".into())
                } else {
                    self.files.save_all().map(|name| format!("{name} has changes that could not be saved. Look at it in the right panel first."))
                };
                if self.updater.stuck.is_some() {
                    return Task::none();
                }
                self.persist();
                return match crate::driver::restart(&exe) {
                    Ok(()) => {
                        // The new one listens for paired devices, at the same port.
                        self.link.stop();
                        crate::leave::for_certain(std::time::Duration::ZERO);
                        iced::exit()
                    }
                    Err(e) => {
                        self.updater.stuck = Some(format!("{e:#}"));
                        Task::none()
                    }
                };
            }
            UpdMsg::Ready(msg) => return self.update_ready(msg),
        }
        Task::none()
    }

    pub fn s_updates(&self, t: Tokens) -> Column<'_, Msg> {
        let u = &self.updater;
        let ready = self.ready_cards(t);
        // Where ready-made ones are taken, building it here is for those who want to.
        let (title, about, look) = match ready {
            Some(_) => ("From the source".to_owned(), "The newest main, built on this computer with Rust, and with open pull requests if you like.".to_owned(), "Look at it"),
            None => ("Polaris".to_owned(), version(), "Check for updates"),
        };
        // What there is to do about it: under the pull requests, which change it.
        let mut act: Vec<El<'_>> = vec![];
        let mut body = column![
            row![
                column![text(title).size(t.s(14.0)), text(about).size(t.s(12.0)).color(t.muted_foreground)].spacing(4).width(Length::Fill),
                small_button(t, if u.checking { "Checking…" } else { look }, Msg::Update(UpdMsg::Check), false),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
        ]
        .spacing(10);
        match &u.check {
            None => {}
            Some(Err(e)) => body = body.push(text(e.clone()).size(t.s(12.0)).color(t.error)),
            Some(Ok(c)) => {
                let head = if c.newer.is_empty() && !c.unknown_base {
                    "You have the latest version.".to_owned()
                } else if c.unknown_base {
                    format!("The latest is {}. This build's commit is unknown, so updating builds it to be sure.", short(&c.latest))
                } else {
                    format!("{} change{} on GitHub that this build does not have:", c.newer.len(), if c.newer.len() == 1 { "" } else { "s" })
                };
                let mut list = column![text(head).size(t.s(12.0))].spacing(3);
                for s in c.newer.iter().take(12) {
                    list = list.push(text(format!("•  {s}")).size(t.s(12.0)).color(t.muted_foreground));
                }
                if c.newer.len() > 12 {
                    list = list.push(text(format!("and {} more", c.newer.len() - 12)).size(t.s(12.0)).color(t.muted_foreground));
                }
                body = body.push(list);
                if !c.gone.is_empty() {
                    body = body.push(text(format!("{} in this build was closed on GitHub: the next update leaves it out.", update::numbers(c.gone.iter().copied()))).size(t.s(12.0)).color(t.warning));
                }
                if let Some(why) = update::blocker() {
                    act.push(text(why).size(t.s(12.0)).color(t.warning).into());
                } else if u.wanted().is_some() && !c.current_with(&u.picked) && !u.running && !u.asking && !matches!(u.done, Some(Ok(_))) {
                    act.push(small_button(t, "Update", Msg::Update(UpdMsg::Ask), false));
                } else if u.fits.is_none() && u.wanted().is_none() {
                    // It keeps the button's place: the rows over it must not jump at each pick.
                    act.push(small_button(t, "Checking what fits…", Msg::Update(UpdMsg::Ask), false));
                } else if u.wanted().is_none() {
                    act.push(text("Switch off the pull requests that conflict to update.").size(t.s(12.0)).color(t.warning).into());
                }
            }
        }
        if u.asking {
            act.push(
                column![
                    text(format!(
                        "Polaris downloads {} into {}, builds it with your Rust (a few minutes, the app keeps working), and puts the new program in place of this one.",
                        update::REPO,
                        update::source_dir().display()
                    ))
                    .size(t.s(12.0)),
                ]
                .push(self.updater_warning().map(|w| text(w).size(t.s(12.0)).color(t.warning)))
                .push(
                    row![small_button(t, "Download and build", Msg::Update(UpdMsg::Run), false), small_button(t, "Cancel", Msg::Update(UpdMsg::Cancel), false)].spacing(8),
                )
                .spacing(8)
                .into(),
            );
        }
        if u.running {
            act.push(text("Updating…").size(t.s(12.0)).color(t.muted_foreground).into());
        }
        match &u.done {
            Some(Ok(exe)) => {
                act.push(
                    row![
                        text("The update is installed. Restart to use it.").size(t.s(12.0)).color(t.primary_text).width(Length::Fill),
                        small_button(t, "Restart now", Msg::Update(UpdMsg::Restart(exe.clone())), false),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .into(),
                );
                act.extend(u.stuck.clone().map(|why| text(why).size(t.s(12.0)).color(t.warning).into()));
            }
            Some(Err(e)) => act.push(text(e.clone()).size(t.s(12.0)).color(t.error).into()),
            None => {}
        }
        if !u.lines.is_empty() {
            act.push(crate::providers_view::code(t, u.lines.iter().cloned().collect::<Vec<_>>().join("\n")));
        }
        let act = (!act.is_empty()).then(|| card(t, None, vec![container(Column::with_children(act).spacing(10)).padding(16).into()]));
        // How building it here goes, for those who looked at that.
        let how = (ready.is_none() || u.check.is_some()).then(|| {
            card(
                t,
                Some("How it works"),
                vec![setting_row(
                    t,
                    "From the GitHub repository",
                    "Checking only fetches with git. Updating builds the latest main, with the pull requests you picked merged in, with cargo (Rust 1.95 or later). Your threads and settings stay as they are.",
                    space().into()
                )],
            )
        });
        let own = card(t, Some(if ready.is_some() { "Build it yourself" } else { "Updates" }), vec![container(body).padding(16).into()]);
        column![].push(ready.map(|cards| cards.spacing(12))).push(own).push(self.pulls_card(t)).push(act).push(how)
    }

    /// What bringing pull requests along means, before it is done.
    fn updater_warning(&self) -> Option<String> {
        let pulls = self.updater.wanted().unwrap_or_default();
        if pulls.is_empty() {
            return None;
        }
        let mut authors: Vec<&str> = pulls.iter().map(|p| p.author.as_str()).collect();
        authors.sort_unstable();
        authors.dedup();
        Some(format!("It also builds in {} by {}. That code is not part of Polaris yet, and it runs with your access: bring in only what you trust.", update::numbers(pulls.iter().map(|p| p.number)), authors.join(", ")))
    }

    /// The open pull requests, each with a switch to have it in the next update.
    fn pulls_card(&self, t: Tokens) -> Option<El<'_>> {
        let u = &self.updater;
        let c = u.checked().filter(|_| update::blocker().is_none())?;
        let line = |s: String, ink| -> El<'_> { container(text(s).size(t.s(12.0)).color(ink)).padding(16).into() };
        let rows = match &c.pulls {
            Err(e) => vec![line(format!("The open pull requests could not be listed: {e}"), t.error)],
            Ok(open) if open.is_empty() => vec![line("There are no open pull requests.".into(), t.muted_foreground)],
            Ok(open) => {
                let mut rows: Vec<El<'_>> = open.iter().map(|p| self.pull_row(t, c, p)).collect();
                if let Some(Err(e)) = &u.fits {
                    rows.insert(0, line(e.clone(), t.error));
                }
                rows
            }
        };
        Some(card(t, Some("Bring in open pull requests"), rows))
    }

    fn pull_row<'a>(&'a self, t: Tokens, c: &'a Check, p: &'a Pull) -> El<'a> {
        let u = &self.updater;
        let picked = u.picked.contains(&p.number);
        let mut note = format!("by {}", p.author);
        if p.draft {
            note.push_str(" · draft");
        }
        match c.included.iter().find(|(n, _)| *n == p.number) {
            Some((_, head)) if *head == p.head => note.push_str(" · in this build"),
            Some(_) => note.push_str(" · in this build, with new commits since"),
            None => {}
        }
        let blocked = match &u.fits {
            Some(Ok(f)) => f.blocked.get(&p.number),
            _ => None,
        };
        match blocked {
            Some(Some(other)) => note.push_str(&format!(" · conflicts with #{other}")),
            Some(None) => note.push_str(" · conflicts with the latest version"),
            None => {}
        }
        // One that does not fit can only be switched off.
        let can = picked || (blocked.is_none() && !matches!(u.fits, Some(Err(_))));
        let number = p.number;
        let control: El<'a> = if can && !u.running { sw(t, picked, move |on| Msg::Update(UpdMsg::Pick(number, on))) } else { space().into() };
        // Not a `setting_row`: its name has one line, and a title can need more.
        let title = text(format!("#{} {}", p.number, p.title)).size(t.s(14.0)).font(crate::uifont::medium()).color(t.foreground);
        let words = column![title, text(note).size(t.s(12.0)).color(t.muted_foreground)].spacing(4).width(Length::Fill);
        container(row![words, control].spacing(32).align_y(Alignment::Center)).padding([12, 16]).width(Length::Fill).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_picks_that_fit_are_built() {
        let pull = |number| Pull { number, title: String::new(), author: String::new(), draft: false, head: String::new() };
        let check = Check { latest: String::new(), newer: vec![], unknown_base: false, pulls: Ok(vec![pull(1), pull(2)]), included: vec![], gone: vec![] };
        let mut u = Updater { check: Some(Ok(check)), ..Default::default() };
        assert_eq!(u.wanted(), Some(vec![]), "plain main needs no answer");
        u.picked = [1, 2].into();
        assert_eq!(u.wanted(), None, "not known yet");
        u.fits = Some(Ok(Fits { head: String::new(), blocked: [(2, Some(1))].into() }));
        assert_eq!(u.wanted(), None);
        u.picked.remove(&2);
        assert_eq!(u.wanted(), Some(vec![pull(1)]));
        u.fits = Some(Err("git is too old".into()));
        assert_eq!(u.wanted(), None);
    }
}
