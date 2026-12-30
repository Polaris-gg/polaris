//! "Publish repository": one without a remote goes to GitHub or a Forgejo server
//! (`PublishRepositoryDialog` in `GitActionsControl.tsx`; making it is in `polaris_core::publish`).

use super::*;
use iced::widget::column;
use polaris_core::publish::{self, Look, Place};
use polaris_core::pulls::{Forge, parse_repo_input};

/// The dialog's field.
pub const REPO: &str = "publish-repository";
pub(super) const FAILED: &str = "Publish failed";

pub struct Publishing {
    project_id: String,
    dir: PathBuf,
    /// `None` while the servers are asked who you are.
    look: Option<Look>,
    /// Which of its places.
    at: usize,
    /// `owner/name`, as it is typed.
    repo: String,
    private: bool,
    error: Option<String>,
}

/// What was asked for last in a folder. After a failure it is offered again, with the reason.
pub struct Wish {
    forge: Forge,
    repo: String,
    private: bool,
    pub(super) why: Option<String>,
}

#[derive(Clone, Debug)]
pub enum PublishMsg {
    Looked(PathBuf, Look),
    At(usize),
    Repo(String),
    Private(bool),
    Go,
    /// Where it says who is signed in.
    Settings,
}

/// The field takes the keys.
pub fn focus() -> Task<Msg> {
    iced::widget::operation::focus(REPO).chain(iced::widget::operation::move_cursor_to_end(REPO))
}

/// The same repository with somebody else as its owner, unless it is one of a third party.
fn moved(repo: &str, from: &str, to: &str) -> String {
    match repo.split_once('/') {
        Some((owner, name)) if owner == from => format!("{to}/{name}"),
        _ => repo.to_owned(),
    }
}

impl App {
    pub(super) fn begin_publish(&mut self, project_id: String, dir: PathBuf) -> Task<Msg> {
        let private = self.ship.wishes.get(&dir).is_none_or(|w| w.private);
        self.ship.dialog = Some(Dialog::Publish(Publishing { project_id, dir: dir.clone(), look: None, at: 0, repo: String::new(), private, error: None }));
        Task::perform(publish::look(dir.clone()), move |look| on(ShipMsg::Publish(PublishMsg::Looked(dir.clone(), look))))
    }

    pub(super) fn publish_update(&mut self, msg: PublishMsg) -> Task<Msg> {
        let Some(Dialog::Publish(p)) = &mut self.ship.dialog else { return Task::none() };
        match msg {
            PublishMsg::Looked(dir, look) if p.dir == dir => {
                let wish = self.ship.wishes.get(&dir).and_then(|w| Some((look.places.iter().position(|place| place.forge == w.forge)?, w.repo.clone(), w.why.clone())));
                let named = || {
                    let name = self.store.state.projects.iter().find(|one| one.id == p.project_id).map(|one| publish::name_for(&one.name)).unwrap_or_default();
                    look.places.first().map(|place| (0, format!("{}/{name}", place.owner), None))
                };
                (p.at, p.repo, p.error) = wish.or_else(named).unwrap_or_default();
                p.look = Some(look);
                return focus();
            }
            PublishMsg::Looked(..) => {}
            PublishMsg::At(at) => {
                if let Some(places) = p.look.as_ref().map(|look| &look.places) && let (Some(from), Some(to)) = (places.get(p.at), places.get(at)) {
                    (p.repo, p.at, p.error) = (moved(&p.repo, &from.owner, &to.owner), at, None);
                }
            }
            PublishMsg::Repo(repo) => (p.repo, p.error) = (repo, None),
            PublishMsg::Private(private) => p.private = private,
            PublishMsg::Settings => {
                self.ship.dialog = None;
                return self.update_inner(Msg::GoSection(Section::SourceControl));
            }
            PublishMsg::Go => {
                let Some(place) = p.look.as_ref().and_then(|look| look.places.get(p.at)).cloned() else { return Task::none() };
                let repo = match parse_repo_input(&p.repo, &place.forge) {
                    Ok(repo) => repo,
                    Err(why) => {
                        p.error = Some(why);
                        return Task::none();
                    }
                };
                let (id, dir, private) = (p.project_id.clone(), p.dir.clone(), p.private);
                self.ship.dialog = None;
                self.ship.wishes.insert(dir.clone(), Wish { forge: place.forge.clone(), repo: repo.clone(), private, why: None });
                return self.set_off(id, dir, Job::Publish { place, repo, private });
            }
        }
        Task::none()
    }
}

/// Makes it and pushes to it.
pub(super) async fn carry_out(dir: &Path, place: &Place, repo: String, private: bool, row: &mut Teller) -> Result<(String, String), Trouble> {
    let failed = |title: &'static str| move |e: anyhow::Error| Trouble { title, why: format!("{e:#}"), message: None };
    row.say("Creating repository...").await;
    publish::create(dir, place, &repo, private).await.map_err(failed(FAILED))?;
    row.say("Pushing...").await;
    // It is there now, so what is offered next is a push.
    publish::push(dir, &place.forge).await.map_err(failed("The repository was created, but the push failed"))?;
    Ok((format!("Published {repo}"), format!("It is on {} now.", place.forge.name())))
}

pub(super) fn dialog<'a>(t: Tokens, p: &'a Publishing) -> El<'a> {
    let to = |m: PublishMsg| on(ShipMsg::Publish(m));
    let quiet = |words: String| text(words).size(t.s(12.0)).line_height(1.4).color(t.muted_foreground);
    let title = |words: &'static str| text(words).size(t.s(14.0)).font(uifont::medium()).color(t.foreground);
    let cancel = ui::btn("Cancel").on(on(ShipMsg::Close)).el(t);
    let head = "Publish repository";
    let Some(look) = &p.look else {
        let wait = row![spinner("loader-circle", t.s(16.0), t.muted_foreground, true), quiet("Looking where you are signed in...".into())].spacing(8).align_y(Alignment::Center);
        return over(t, ui::dialog(t, 480.0, head, "", Some(wait.into()), vec![cancel]));
    };
    if look.places.is_empty() {
        let note = "Polaris uses the GitHub CLI for this, or fj with a Forgejo server, and you are signed in to neither. Run “gh auth login” in a terminal, then try again.";
        let look_there = ui::btn("Source Control settings").primary().on(to(PublishMsg::Settings)).el(t);
        return over(t, ui::dialog(t, 480.0, head, note, None, vec![cancel, look_there]));
    }

    let mut body = column![].spacing(16);
    if look.places.len() > 1 {
        let all = look.places.iter().enumerate().map(|(i, place)| (place.forge.name().into(), None, i == p.at, Some(to(PublishMsg::At(i)))));
        body = body.push(column![title("Where"), ui::segments(t, all)].spacing(6));
    }
    let field = crate::fields::input("owner/name", &p.repo, move |v| to(PublishMsg::Repo(v)), move |i| {
        i.id(REPO).font(uifont::current()).size(t.s(14.0)).padding([7, 10]).width(Length::Fill).on_submit(to(PublishMsg::Go)).style(move |_, s| ui::field_style(t, s))
    });
    let under = match &p.error {
        Some(why) => text(why).size(t.s(12.0)).line_height(1.4).color(t.error_text),
        None => quiet(match look.branches.as_slice() {
            [main, own] => format!("{main} and {own} are pushed there."),
            all => format!("{} is pushed there.", all.join(", ")),
        }),
    };
    body = body.push(column![title("Repository"), field, under].spacing(6));
    let sight = [("Private", true), ("Public", false)].map(|(word, private)| (word.into(), None, private == p.private, Some(to(PublishMsg::Private(private)))));
    let who = if p.private { "Only people you invite can see it." } else { "Everybody can see it, also the names and email addresses in its commits." };
    body = body.push(column![title("Visibility"), ui::segments(t, sight), quiet(who.into())].spacing(6));
    let go = ui::btn("Publish").primary().on(to(PublishMsg::Go)).el(t);
    over(t, ui::dialog(t, 480.0, head, "Pick where to host it, then point us at a repo to push to.", Some(body.into()), vec![cancel, go]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_server_has_you_by_another_name() {
        assert_eq!(moved("harbor-ann/tides", "harbor-ann", "ann"), "ann/tides");
        assert_eq!(moved("harbor/tides", "harbor-ann", "ann"), "harbor/tides", "an organization stays");
        assert_eq!(moved("tides", "harbor-ann", "ann"), "tides");
    }

    #[test]
    fn a_repository_is_named_and_sent_off() {
        crate::alone::run("shipping::publish::tests::in_the_app");
    }

    #[ignore = "`a_repository_is_named_and_sent_off` runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("Tide table");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        let folder = app.project(&project).unwrap().path.clone();
        let place = |forge: Forge, owner: &str| Place { forge, owner: owner.into() };
        let look = Look { places: vec![place(Forge::GitHub, "harbor-ann"), place(Forge::Forgejo("git.example.com".into()), "ann")], branches: vec!["main".into()] };
        let say = |app: &mut App, m| drop(app.update(on(ShipMsg::Publish(m))));
        let now = |app: &App| match &app.ship.dialog {
            Some(Dialog::Publish(p)) => (p.repo.clone(), p.at, p.private, p.error.is_some()),
            _ => panic!("no dialog"),
        };
        drop(app.begin_publish(project.clone(), folder.clone()));
        say(&mut app, PublishMsg::Go);
        say(&mut app, PublishMsg::Looked(dir.clone(), look.clone()));
        assert_eq!(now(&app), (String::new(), 0, true, false), "what another folder was asked about is not for this one");
        say(&mut app, PublishMsg::Looked(folder.clone(), look.clone()));
        assert_eq!(now(&app), ("harbor-ann/Tide-table".into(), 0, true, false));
        say(&mut app, PublishMsg::At(1));
        assert_eq!(now(&app).0, "ann/Tide-table");
        say(&mut app, PublishMsg::Repo("Tide table".into()));
        say(&mut app, PublishMsg::Go);
        assert!(now(&app).3, "that is no name of a repository");
        say(&mut app, PublishMsg::Repo("harbor/tides".into()));
        say(&mut app, PublishMsg::Private(false));
        assert!(!now(&app).3);
        drop(app.view());
        say(&mut app, PublishMsg::Go);
        assert!(app.ship.dialog.is_none() && app.shipping(&folder));

        // It failed: the next try begins with what was typed, and says why.
        let end = Err(Trouble { title: FAILED, why: "Name already exists on this account".into(), message: None });
        drop(app.update(on(ShipMsg::Ended(project.clone(), folder.clone(), end))));
        drop(app.begin_publish(project.clone(), folder.clone()));
        say(&mut app, PublishMsg::Looked(folder.clone(), look));
        assert_eq!(now(&app), ("harbor/tides".into(), 1, false, true));
        say(&mut app, PublishMsg::Repo("harbor/tide".into()));
        assert!(!now(&app).3);
        // Signed in nowhere.
        drop(app.begin_publish(project, folder.clone()));
        say(&mut app, PublishMsg::Looked(folder, Look::default()));
        drop(app.view());
        say(&mut app, PublishMsg::Go);
        assert!(app.ship.dialog.is_some());
        say(&mut app, PublishMsg::Settings);
        assert!(app.ship.dialog.is_none() && app.page == Page::Settings(Section::SourceControl));
    }
}
