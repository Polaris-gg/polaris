//! The part of Settings → Updates for a copy that came from GitHub's releases: the next one lies
//! ready there (`polaris_core::update::ready`). It looks by itself now and then, and says so with
//! a sign at the foot of the sidebar; nothing is downloaded before the user asks for it.

use super::*;
use iced::widget::column;
use polaris_core::update::ready::{self, Line, Package, Ready, Step};

/// The first look comes a minute after the start, the others twelve hours apart ([`Msg::Tick`]
/// comes every five seconds).
const FIRST: u64 = 12;
const APART: u64 = 12 * 60 * 12;

#[derive(Debug, Clone)]
pub enum ReadyMsg {
    Look,
    Found(Line, Result<Ready, String>),
    Get,
    Step(Step),
    Placed(Result<PathBuf, String>),
    /// Take every change, or only the numbered releases.
    Every(bool),
}

#[derive(Default)]
pub struct Packages {
    /// What this copy came as. Nothing: it was built on some computer, and is built again there.
    pub came_as: Option<Line>,
    looking: bool,
    pub found: Option<Result<Ready, String>>,
    /// How far the update is that is being put in.
    under_way: Option<Step>,
    placed: Option<Result<PathBuf, String>>,
}

impl Packages {
    pub fn new() -> Self {
        Self { came_as: ready::line(), ..Self::default() }
    }

    /// The newer Polaris that lies ready or was put in, until it runs.
    fn next(&self) -> Option<&Ready> {
        self.found.as_ref()?.as_ref().ok().filter(|r| r.newer)
    }

    fn placed(&self) -> Option<&PathBuf> {
        self.placed.as_ref()?.as_ref().ok()
    }

    /// What the user should know wherever they are.
    pub fn sign(&self) -> Option<String> {
        self.next().map(|next| if self.placed().is_some() { "Restart to update Polaris".into() } else { format!("{} is ready", called(next)) })
    }
}

fn called(ready: &Ready) -> String {
    match ready.line {
        Line::Releases => format!("Polaris {}", ready.name),
        Line::Newest => "A newer build of Polaris".into(),
    }
}

/// `43 MB`
fn megabytes(bytes: u64) -> String {
    format!("{} MB", bytes.div_ceil(1 << 20))
}

impl App {
    /// The builds this copy takes: as it came, or as the user chose since.
    fn update_line(&self) -> Option<Line> {
        let came_as = self.updater.packages.came_as?;
        Some(self.settings().every_change.map_or(came_as, |every| if every { Line::Newest } else { Line::Releases }))
    }

    /// Looks whether a newer one is ready, when it is time to.
    pub(crate) fn update_beat(&mut self) -> Task<Msg> {
        let due = self.ticks % APART == FIRST && self.settings().look_for_updates;
        if due { self.update_ready(ReadyMsg::Look) } else { Task::none() }
    }

    pub(super) fn update_ready(&mut self, msg: ReadyMsg) -> Task<Msg> {
        let line = self.update_line();
        let p = &mut self.updater.packages;
        let say = |msg| Msg::Update(UpdMsg::Ready(msg));
        match msg {
            ReadyMsg::Look => {
                let Some(line) = line.filter(|_| !p.looking && p.under_way.is_none() && p.placed().is_none()) else { return Task::none() };
                p.looking = true;
                return Task::perform(async move { ready::look(line).await.map_err(|e| format!("{e:#}")) }, move |r| say(ReadyMsg::Found(line, r)));
            }
            ReadyMsg::Found(of, found) => {
                p.looking = false;
                if line != Some(of) {
                    // The user chose the other builds meanwhile.
                    return self.update_ready(ReadyMsg::Look);
                }
                // Without a network the one that was found before still lies ready.
                if found.is_ok() || p.next().is_none() {
                    (p.found, p.placed) = (Some(found), None);
                }
            }
            ReadyMsg::Get => {
                let Some(package) = p.next().filter(|r| r.obstacle.is_none()).and_then(|r| r.package.clone()).filter(|_| p.under_way.is_none()) else { return Task::none() };
                (p.under_way, p.placed) = (Some(Step::Got(0)), None);
                return Task::run(fetching(package), |m| m);
            }
            ReadyMsg::Step(step) => p.under_way = p.under_way.and(Some(step)),
            ReadyMsg::Placed(done) => (p.under_way, p.placed) = (None, Some(done)),
            ReadyMsg::Every(every) => {
                if p.under_way.is_some() || p.placed().is_some() {
                    return Task::none();
                }
                p.found = None;
                self.store.state.settings.every_change = Some(every);
                self.persist();
                return self.update_ready(ReadyMsg::Look);
            }
        }
        Task::none()
    }

    /// The cards of a copy that takes ready-made builds, over those for building it here.
    pub(super) fn ready_cards(&self, t: Tokens) -> Option<Column<'_, Msg>> {
        let line = self.update_line()?;
        let p = &self.updater.packages;
        let say = |msg| Msg::Update(UpdMsg::Ready(msg));
        let small = |words: String, ink| text(words).size(t.s(12.0)).color(ink);
        let mut body = column![
            row![
                column![text("Polaris").size(t.s(14.0)), small(version(), t.muted_foreground)].spacing(4).width(Length::Fill),
                small_button(t, if p.looking { "Looking…" } else { "Check for updates" }, say(ReadyMsg::Look), false),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
        ]
        .spacing(12);
        match &p.found {
            None => {}
            Some(Err(why)) => body = body.push(small(why.clone(), t.error)),
            Some(Ok(found)) if !found.newer => body = body.push(small("You have the latest version.".into(), t.muted_foreground)),
            Some(Ok(next)) => {
                let news = crate::ui::btn("What's new").small().on_maybe(next.page.parse().ok().map(Msg::LinkClicked)).el(t);
                let size = next.package.as_ref().map_or(0, |package| package.size);
                body = match (p.placed(), p.under_way) {
                    (Some(exe), _) => {
                        let again = crate::ui::btn("Restart now").small().primary().on(Msg::Update(UpdMsg::Restart(exe.clone()))).el(t);
                        body.push(told(t, format!("{} is installed.", called(next)), vec![again])).push(self.updater.stuck.clone().map(|why| small(why, t.warning)))
                    }
                    (_, Some(step)) => {
                        let (words, part) = match step {
                            Step::Got(got) => (format!("Downloading {} of {}…", megabytes(got), megabytes(size)), got as f32 / size.max(1) as f32),
                            Step::Placing => ("Checking and installing…".into(), 1.0),
                        };
                        let bar = iced::widget::progress_bar(0.0..=1.0, part).girth(t.s(4.0)).style(move |_| iced::widget::progress_bar::Style {
                            background: t.muted.into(),
                            bar: t.primary.into(),
                            border: iced::border::rounded(t.s(2.0)),
                        });
                        body.push(small(words, t.muted_foreground)).push(bar)
                    }
                    _ => {
                        let get = crate::ui::btn("Update").small().primary().on(say(ReadyMsg::Get)).el(t);
                        let can = next.package.is_some() && next.obstacle.is_none();
                        let why = if next.package.is_none() { Some("There is no package for this computer yet.".to_owned()) } else { next.obstacle.clone() };
                        let head = if can { format!("{} is ready ({}).", called(next), megabytes(size)) } else { format!("{} is out.", called(next)) };
                        let deeds = if can { vec![news, get] } else { vec![news, download_page(t)] };
                        body.push(told(t, head, deeds)).push(why.map(|why| small(why, t.warning)))
                    }
                };
            }
        }
        if let Some(Err(why)) = &p.placed {
            body = body.push(small(why.clone(), t.error));
        }
        let every = line == Line::Newest;
        let choice = [("Releases", !every, false), ("Every change", every, true)].map(|(name, on, every)| (name.into(), None, on, (!on).then(|| say(ReadyMsg::Every(every)))));
        let look = self.settings().look_for_updates;
        Some(column![
            card(t, Some("Updates"), vec![container(body).padding(16).into()]),
            card(
                t,
                None,
                vec![
                    setting_row(
                        t,
                        "Updates from",
                        "Releases are the numbered versions. With every change you get the newest build of main: sooner, and less tried.",
                        crate::ui::segments(t, choice),
                    ),
                    setting_row(
                        t,
                        "Look for updates",
                        "Asks GitHub a minute after the start and every twelve hours. Nothing is downloaded before you press Update. Your threads and settings stay as they are.",
                        sw(t, look, |_| Msg::Toggle(Flag::LookForUpdates)),
                    ),
                ],
            ),
        ])
    }
}

/// What is so, and what can be done about it.
fn told<'a>(t: Tokens, words: String, deeds: Vec<El<'a>>) -> El<'a> {
    let words = text(words).size(t.s(14.0)).font(crate::uifont::medium()).width(Length::Fill);
    row![words].extend(deeds).spacing(8).align_y(Alignment::Center).into()
}

fn download_page<'a>(t: Tokens) -> El<'a> {
    crate::ui::btn("Download page").small().on_maybe("https://github.com/polaris-gg/polaris/releases".parse().ok().map(Msg::LinkClicked)).el(t)
}

fn fetching(package: Package) -> impl iced::futures::Stream<Item = Msg> {
    iced::stream::channel(64, async move |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
        use iced::futures::{SinkExt, future};
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut steps = out.clone();
        let forward = async move {
            while let Some(step) = rx.recv().await {
                let _ = steps.send(Msg::Update(UpdMsg::Ready(ReadyMsg::Step(step)))).await;
            }
        };
        let (done, ()) = future::join(ready::install(package, tx), forward).await;
        let _ = out.send(Msg::Update(UpdMsg::Ready(ReadyMsg::Placed(done.map_err(|e| format!("{e:#}")))))).await;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(line: Line, newer: bool) -> Ready {
        Ready { line, name: "0.9.0".into(), page: "https://here".into(), newer, package: None, obstacle: None }
    }

    #[test]
    fn a_newer_one_is_told_until_it_runs() {
        let mut p = Packages { came_as: Some(Line::Releases), ..Packages::default() };
        assert_eq!(p.sign(), None);
        p.found = Some(Ok(next(Line::Releases, false)));
        assert_eq!(p.sign(), None, "this is the latest");
        p.found = Some(Ok(next(Line::Releases, true)));
        assert_eq!(p.sign().as_deref(), Some("Polaris 0.9.0 is ready"));
        p.placed = Some(Err("no room".into()));
        assert_eq!(p.sign().as_deref(), Some("Polaris 0.9.0 is ready"), "it can be tried again");
        p.placed = Some(Ok("polaris".into()));
        assert_eq!(p.sign().as_deref(), Some("Restart to update Polaris"));
        assert_eq!((megabytes(1), megabytes(43 << 20)), ("1 MB".into(), "43 MB".into()));
    }

    #[test]
    fn the_builds_can_be_chosen() {
        crate::alone::run("update_view::ready::tests::choosing");
    }

    #[ignore = "the_builds_can_be_chosen runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn choosing() {
        if crate::alone::folder().is_none() {
            return;
        }
        let (mut app, _) = App::new();
        // Whatever these tests were built as.
        app.updater.packages.came_as = None;
        assert_eq!(app.update_line(), None, "built here: nothing is asked for");
        app.ticks = FIRST;
        drop(app.update_beat());
        assert!(!app.updater.packages.looking);

        app.updater.packages.came_as = Some(Line::Releases);
        let say = |app: &mut App, msg| drop(app.update(Msg::Update(UpdMsg::Ready(msg))));
        drop(app.update_beat());
        assert!(app.updater.packages.looking, "a minute after the start");
        // The answer about the releases comes after the user wanted every change.
        app.updater.packages.looking = false;
        say(&mut app, ReadyMsg::Every(true));
        assert_eq!((app.update_line(), app.settings().every_change), (Some(Line::Newest), Some(true)));
        say(&mut app, ReadyMsg::Found(Line::Releases, Ok(next(Line::Releases, true))));
        assert!(app.updater.packages.sign().is_none() && app.updater.packages.looking, "it asks again");
        say(&mut app, ReadyMsg::Found(Line::Newest, Ok(next(Line::Newest, true))));
        assert_eq!(app.updater.packages.sign().as_deref(), Some("A newer build of Polaris is ready"));
        say(&mut app, ReadyMsg::Get);
        assert!(app.updater.packages.under_way.is_none(), "there is no package for this computer");
        say(&mut app, ReadyMsg::Found(Line::Newest, Err("no network".into())));
        assert!(app.updater.packages.sign().is_some(), "it still lies ready");

        // Put in, it stays offered for a restart, also when that has to wait for an agent.
        say(&mut app, ReadyMsg::Placed(Ok("polaris-next".into())));
        say(&mut app, ReadyMsg::Look);
        assert!(!app.updater.packages.looking, "nothing more to look for");
        let work = crate::alone::folder().unwrap().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let project = app.store.add_project(&work).unwrap();
        let id = app.store.add_thread(&project, polaris_core::model::ProviderKind::Claude).unwrap();
        drop(app.start_turn(id, "go on".into(), vec![]));
        drop(app.update(Msg::Update(UpdMsg::Restart("polaris-next".into()))));
        assert!(app.updater.stuck.as_deref().is_some_and(|why| why.contains("still working")));
        assert_eq!(app.updater.packages.sign().as_deref(), Some("Restart to update Polaris"));

        app.ticks = FIRST;
        app.updater.packages = Packages { came_as: Some(Line::Newest), ..Packages::default() };
        drop(app.update(Msg::Toggle(Flag::LookForUpdates)));
        drop(app.update_beat());
        assert!(!app.updater.packages.looking, "switched off");
    }
}
