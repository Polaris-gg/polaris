//! The "Add project" dialog: open a folder, create one, or clone from a host. New and
//! cloned projects go in Polaris's projects folder (`clone::projects_root`) as
//! `<name>-#<n>`; _Change_ picks another folder for this one project only. _Several repositories_
//! clones a list of them, or all of an organization's, into one project (`clone_many`).

use crate::app::*;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::view::*;
use crate::notes::Tone;
use iced::futures::SinkExt;
use iced::widget::{button, column, container, row, space, stack, text_editor};
use crate::uifont::text;
use iced::{Alignment, Background, Border, Color, Length, Shadow, Task, Vector};
use polaris_core::clone::Host;
use polaris_core::clone_many::{self, Made, Progress};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddSource {
    Folder,
    New,
    /// A folder for a chat that edits what is open in Roblox Studio (`roblox_view.rs`).
    Roblox,
    Clone(Host),
    /// Several repositories in one project folder.
    Many,
}

/// The clones of one _Several repositories_: set, it ends them. Also tells one from another.
pub type Stop = Arc<AtomicBool>;

#[derive(Clone, Debug)]
pub enum ManyMsg {
    Edit(text_editor::Action),
    Stop,
    Step(Stop, Progress),
    Done(Stop, Result<Made, String>),
}

impl AddSource {
    pub fn title(self) -> String {
        match self {
            AddSource::Folder => "Open a folder".into(),
            AddSource::New => "Create a new folder".into(),
            AddSource::Roblox => "Edit in Roblox Studio".into(),
            AddSource::Clone(h) => format!("Clone from {}", h.label()),
            AddSource::Many => "Clone several repositories".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct AddProject {
    pub source: Option<AddSource>,
    /// What is typed; for several repositories the project's name, which can stay empty.
    pub input: String,
    /// The repositories and organizations to clone (`AddSource::Many`).
    pub repos: text_editor::Content,
    /// The clones this dialog started and how far they are. They go on when it is closed.
    pub cloning: Option<(Stop, Progress)>,
    /// The folder they go in: once it is there, `target` would name the next number.
    cloning_into: Option<PathBuf>,
    /// The folder new projects go in: the projects folder until _Change_ picks another.
    pub dest: PathBuf,
    /// The projects folder, shown again by _Use the Polaris folder_.
    pub root: PathBuf,
    pub busy: bool,
    pub error: Option<String>,
}

impl AddProject {
    /// Always opens on the projects folder, whatever was picked last time.
    pub fn new(root: PathBuf) -> Self {
        Self { source: None, input: String::new(), repos: text_editor::Content::new(), cloning: None, cloning_into: None, dest: root.clone(), root, busy: false, error: None }
    }

    /// The name the project gets when none is typed.
    fn repos_name(&self) -> String {
        clone_many::parse(&self.repos.text()).map_or_else(|_| "my-project".into(), |s| clone_many::default_name(&s))
    }

    /// The folder the project will get, once something is typed.
    pub fn target(&self) -> Option<PathBuf> {
        if self.cloning.is_some() {
            return self.cloning_into.clone();
        }
        let name = match self.source? {
            AddSource::Folder => return None,
            AddSource::New | AddSource::Roblox => self.input.trim().to_owned(),
            AddSource::Clone(h) => polaris_core::clone::clone_url(h, &self.input).ok().map(|u| polaris_core::clone::dir_name(&u))?,
            AddSource::Many if self.input.trim().is_empty() => clone_many::default_name(&clone_many::parse(&self.repos.text()).ok()?),
            AddSource::Many => self.input.trim().to_owned(),
        };
        polaris_core::clone::numbered_dest(&self.dest, &name).ok()
    }
}

/// A path with the home folder written as `~`.
pub fn tilde(p: &Path) -> String {
    let home = polaris_core::platform::home();
    match p.strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() => Path::new("~").join(rest).display().to_string(),
        _ => p.display().to_string(),
    }
}

/// The field of the dialog: a folder, a name or a repository.
pub(crate) const FIELD: &str = "add-project-field";

fn field<'a>(
    t: Tokens,
    placeholder: &str,
    value: &str,
    on: impl Fn(String) -> Msg + 'a,
    more: impl FnOnce(iced::widget::TextInput<'a, Msg>) -> iced::widget::TextInput<'a, Msg>,
) -> El<'a> {
    crate::fields::input(placeholder, value, on, |i| more(i.font(crate::uifont::current()).size(t.s(13.0)).padding(10).style(move |_, s| input_style(t, s))))
}

/// Where the repositories and organizations are listed.
fn repos_field<'a>(t: Tokens, a: &'a AddProject) -> El<'a> {
    let act = |a| Msg::Many(ManyMsg::Edit(a));
    let field = text_editor(&a.repos)
        .font(crate::uifont::current())
        .placeholder("https://github.com/org\nhttps://codeberg.org/org\nowner/repo")
        .on_action(act)
        .height(Length::Shrink)
        .min_height(t.s(84.0))
        .max_height(t.s(200.0))
        .size(t.s(13.0))
        .padding(10)
        .key_binding(|kp| {
            use iced::keyboard::{Key, key::Named};
            if matches!(kp.key, Key::Named(Named::Enter)) && kp.modifiers.command() && matches!(kp.status, text_editor::Status::Focused { .. }) {
                return Some(text_editor::Binding::Custom(Msg::AddSubmit));
            }
            text_editor::Binding::from_key_press(kp)
        })
        .style(move |_, _| text_editor::Style {
            background: t.input.into(),
            border: Border { color: crate::theme::edge(t.card, t.input), width: 1.0, radius: 10.0.into() },
            placeholder: t.muted_foreground,
            value: t.foreground,
            selection: t.primary_subtle,
        });
    crate::fields::editor(field, "add-repos", &a.repos, act)
}

/// How far the clones are, in words.
fn steps(p: &Progress) -> String {
    if p.total == 0 { "Looking up repositories…".into() } else { format!("{} of {} repositories", p.done, p.total) }
}

/// What to say of finished clones: how many there are, and which are missing and why.
fn outcome(made: &Made) -> (Tone, String, String) {
    const NAMED: usize = 3;
    let title = format!("{} {} {}", if made.stopped { "Stopped after" } else { "Cloned" }, made.cloned, if made.cloned == 1 { "repository" } else { "repositories" });
    if made.failed.is_empty() {
        return (if made.stopped { Tone::Info } else { Tone::Good }, title, tilde(&made.folder));
    }
    let mut about: Vec<String> = made.failed.iter().take(NAMED).map(|(name, why)| format!("{name}: {why}")).collect();
    if made.failed.len() > NAMED {
        about.push(format!("and {} more", made.failed.len() - NAMED));
    }
    (Tone::Warn, format!("{title}, {} failed", made.failed.len()), about.join("\n"))
}

/// A clone URL as a short label: no scheme, no `.git`.
fn clone_label(url: &str) -> &str {
    let s = url.split_once("://").map_or(url, |(_, rest)| rest);
    s.strip_suffix(".git").unwrap_or(s)
}

impl App {
    /// The repositories cloned last; a click puts one in the box. Hidden once it is typed in.
    fn recent_clones<'a>(&'a self, t: Tokens, host: Host, input: &str) -> El<'a> {
        let typed = polaris_core::clone::clone_url(host, input).ok();
        let picks: Vec<&String> = self.store.state.recent_clones.iter().filter(|u| typed.as_deref() != Some(u.as_str())).collect();
        if picks.is_empty() {
            return space().height(0).into();
        }
        let mut col = column![text("Recent").size(t.s(11.0)).color(t.muted_foreground)].spacing(2);
        for url in picks {
            col = col.push(
                button(row![icon("history", t.s(12.0), t.muted_foreground), text(clone_label(url).to_owned()).size(t.s(12.0)).color(t.foreground)].spacing(8).align_y(Alignment::Center))
                    .on_press(Msg::AddInput(url.clone()))
                    .width(Length::Fill)
                    .padding([5, 8])
                    .flat(None, t.accent, t.foreground, 8.0),
            );
        }
        col.into()
    }

    /// Starts cloning what the dialog lists.
    pub fn clone_many(&mut self) -> Task<Msg> {
        let Some(a) = &mut self.add else { return Task::none() };
        let (text, name, parent, stop) = (a.repos.text(), a.input.trim().to_owned(), a.dest.clone(), Stop::default());
        a.busy = true;
        a.cloning_into = a.target();
        a.cloning = Some((stop.clone(), Progress::default()));
        let stream = iced::stream::channel(16, async move |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let (id, mut steps) = (stop.clone(), out.clone());
            let forward = async move {
                while let Some(p) = rx.recv().await {
                    let _ = steps.send(Msg::Many(ManyMsg::Step(id.clone(), p))).await;
                }
            };
            let work = clone_many::clone_many(&text, &name, &parent, stop.clone(), move |p| drop(tx.send(p)));
            let (made, ()) = iced::futures::future::join(work, forward).await;
            let _ = out.send(Msg::Many(ManyMsg::Done(stop, made.map_err(|e| format!("{e:#}"))))).await;
        });
        Task::run(stream, |m| m)
    }

    pub fn many_update(&mut self, msg: ManyMsg) -> Task<Msg> {
        // The dialog that started these clones, if it is still open.
        let mine = |a: &&mut AddProject, id: &Stop| a.cloning.as_ref().is_some_and(|c| Arc::ptr_eq(&c.0, id));
        match msg {
            ManyMsg::Edit(action) => {
                if let Some(a) = self.add.as_mut().filter(|a| !a.busy || !action.is_edit()) {
                    if action.is_edit() {
                        a.error = None;
                    }
                    a.repos.perform(action);
                }
            }
            ManyMsg::Stop => {
                if let Some((stop, _)) = self.add.as_ref().and_then(|a| a.cloning.as_ref()) {
                    stop.store(true, Ordering::Relaxed);
                }
            }
            ManyMsg::Step(id, p) => match self.add.as_mut().filter(|a| mine(a, &id)) {
                Some(a) => a.cloning = Some((id, p)),
                None => self.say_on("clone-many", Tone::Busy, "Cloning repositories", steps(&p)),
            },
            ManyMsg::Done(id, Err(e)) => match self.add.as_mut().filter(|a| mine(a, &id)) {
                Some(a) => {
                    a.busy = false;
                    a.cloning = None;
                    a.error = Some(e);
                }
                None => self.say_on("clone-many", Tone::Error, "Failed to clone the repositories", e),
            },
            ManyMsg::Done(id, Ok(made)) => {
                let here = self.add.as_mut().is_some_and(|a| mine(&a, &id));
                if here {
                    self.add = None;
                }
                let (tone, title, about) = outcome(&made);
                self.say_on("clone-many", tone, title, about);
                match self.store.add_project(&made.folder) {
                    // With the dialog closed you are at something else by now: the project waits in the sidebar.
                    Ok(id) if here => {
                        self.page = Page::Chat;
                        self.active_thread = self.latest_thread_of(&id).or_else(|| self.fresh_thread(&id, None).ok());
                        return self.refresh_git();
                    }
                    Ok(_) => {}
                    Err(e) => self.failed("Failed to add project", e),
                }
            }
        }
        Task::none()
    }

    pub fn add_project_overlay<'a>(&'a self, t: Tokens, a: &'a AddProject) -> El<'a> {
        let head_left: El<'a> = match a.source {
            Some(src) => row![
                button(icon("arrow-left", t.s(14.0), t.muted_foreground)).on_press(Msg::AddPick(None)).padding(6).flat(None, t.accent, t.muted_foreground, 6.0),
                text(src.title()).size(t.s(15.0)),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into(),
            None => text("Add project").size(t.s(15.0)).into(),
        };
        let close = button(icon("x", t.s(14.0), t.muted_foreground)).on_press(Msg::CloseAdd).padding(6).flat(None, t.accent, t.muted_foreground, 6.0);

        let source_row = |ic: &'static str, title: &str, hint: &str, src: AddSource| -> El<'a> {
            button(
                row![
                    container(icon(ic, t.s(15.0), t.primary_text)).padding(8).style(move |_| surface(t.primary_subtle, Color::TRANSPARENT, 8.0)),
                    column![text(title.to_owned()).size(t.s(13.0)), text(hint.to_owned()).size(t.s(11.0)).color(t.muted_foreground)].spacing(2).width(Length::Fill),
                    icon("chevron-right", t.s(13.0), t.muted_foreground),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .on_press(Msg::AddPick(Some(src)))
            .width(Length::Fill)
            .padding([8, 10])
            .flat(None, t.accent, t.foreground, 10.0)
        };
        let label = |s: &str| -> El<'a> { text(s.to_owned()).size(t.s(11.0)).color(t.muted_foreground).into() };

        let body: El<'a> = match a.source {
            None => {
                let mut col = column![
                    label("On this computer"),
                    source_row("folder", "Open a folder", "Pick a folder that already exists", AddSource::Folder),
                    source_row("folder-plus", "Create a new folder", "Start an empty project", AddSource::New),
                    source_row("box", "Edit in Roblox Studio", "A chat that works directly in Studio, through MCP", AddSource::Roblox),
                    container(space().height(4)),
                    label("Clone a repository"),
                ]
                .spacing(4);
                col = col.push(source_row("layers", "Several repositories", "A list, or everything in an organization, in one project", AddSource::Many));
                for h in [Host::GitHub, Host::GitLab, Host::Bitbucket, Host::Forgejo, Host::Azure, Host::Url] {
                    col = col.push(source_row("git-branch", h.label(), h.hint(), AddSource::Clone(h)));
                }
                col.into()
            }
            Some(src) => {
                let (prompt, placeholder) = match src {
                    AddSource::Folder => ("Folder", "/path/to/project".to_owned()),
                    AddSource::New => ("Name", "my-project".to_owned()),
                    AddSource::Roblox => ("Name", "my-game".to_owned()),
                    AddSource::Clone(h) => ("Repository", h.hint().to_owned()),
                    AddSource::Many => ("Project name (optional)", a.repos_name()),
                };
                let mut col = column![].spacing(6);
                if src == AddSource::Many {
                    col = col.push(label("Repositories and organizations, one per line")).push(repos_field(t, a));
                    col = col.push(label("Each repository gets its own folder in the project. Private ones of an organization are found where gh (GitHub) or fj (Forgejo) is signed in."));
                }
                col = col.push(label(prompt)).push(field(t, &placeholder, &a.input, Msg::AddInput, |i| i.id(FIELD).on_submit(Msg::AddSubmit)));
                if let AddSource::Clone(host) = src {
                    col = col.push(self.recent_clones(t, host, &a.input));
                }
                if src == AddSource::Folder {
                    col = col.push(
                        button(row![icon("folder", t.s(13.0), t.foreground), text("Browse…").size(t.s(12.0))].spacing(6).align_y(Alignment::Center))
                            .on_press(Msg::AddBrowse)
                            .padding([6, 12])
                            .flat(Some(t.accent), t.border, t.foreground, 8.0),
                    );
                } else {
                    col = col.push(label(if matches!(src, AddSource::New | AddSource::Roblox) { "Create in" } else { "Clone into" }));
                    let shown = a.target().unwrap_or_else(|| a.dest.join("…"));
                    let mut place = row![
                        icon("folder", t.s(13.0), t.muted_foreground),
                        text(tilde(&shown)).size(t.s(13.0)).width(Length::Fill).wrapping(crate::uifont::Wrapping::None),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center);
                    if a.dest != a.root {
                        place = place.push(button(text("Use the Polaris folder").size(t.s(12.0))).on_press(Msg::AddDest(a.root.clone())).padding([6, 10]).flat(None, t.accent, t.muted_foreground, 8.0));
                    }
                    place = place.push(button(text("Change…").size(t.s(12.0))).on_press(Msg::AddBrowse).padding([6, 12]).flat(Some(t.accent), t.border, t.foreground, 8.0));
                    col = col.push(container(place).padding([4, 10]).style(move |_| surface(t.input, crate::theme::edge(t.card, t.input), 10.0)));
                }
                if let Some(e) = &a.error {
                    col = col.push(text(e.clone()).size(t.s(12.0)).color(t.error));
                }
                let go_label = match (a.busy, src) {
                    (true, AddSource::Many) => "Cloning…",
                    (false, AddSource::Many) => "Clone all",
                    (true, AddSource::Clone(_)) => "Cloning…",
                    (true, _) => "Working…",
                    (false, AddSource::Clone(_)) => "Clone",
                    (false, AddSource::New | AddSource::Roblox) => "Create",
                    (false, AddSource::Folder) => "Add",
                };
                let go = button(text(go_label).size(t.s(13.0)).color(t.primary_foreground))
                    .on_press_maybe((!a.busy).then_some(Msg::AddSubmit))
                    .padding([8, 18])
                    .style(move |_, status| iced::widget::button::Style {
                        background: Some(Background::Color(match status {
                            iced::widget::button::Status::Disabled => t.primary_subtle,
                            iced::widget::button::Status::Hovered => t.primary_hover,
                            _ => t.primary,
                        })),
                        text_color: t.primary_foreground,
                        border: Border { radius: 10.0.into(), ..Default::default() },
                        ..Default::default()
                    });
                let mut foot = row![].spacing(8).align_y(Alignment::Center);
                if let Some((stop, p)) = &a.cloning {
                    let stopping = stop.load(Ordering::Relaxed);
                    foot = foot.push(text(if stopping { "Stopping…".to_owned() } else { steps(p) }).size(t.s(12.0)).color(t.muted_foreground));
                    foot = foot.push(space::horizontal());
                    foot = foot.push(button(text("Stop").size(t.s(13.0))).on_press_maybe((!stopping).then_some(Msg::Many(ManyMsg::Stop))).padding([8, 14]).flat(Some(t.accent), t.border, t.foreground, 10.0));
                } else {
                    foot = foot.push(space::horizontal());
                }
                col.push(foot.push(go)).spacing(8).into()
            }
        };

        let card = container(column![row![head_left, space::horizontal(), close].align_y(Alignment::Center), body].spacing(14))
            .padding(18)
            .width(520)
            .style(move |_| container::Style {
                background: Some(Background::Color(t.card)),
                text_color: Some(t.foreground),
                border: Border { color: crate::theme::edge(t.card, t.input), width: 1.0, radius: 16.0.into() },
                shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.4), offset: Vector::new(0.0, 14.0), blur_radius: 44.0 },
                ..Default::default()
            });
        stack![
            crate::ui::behind(Msg::CloseAdd),
            container(crate::anim::reveal(crate::view::solid(card), t.card, 16.0).pop()).center(Length::Fill)
        ]
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_not_cloned_is_named() {
        let made = |cloned, failed: usize, stopped| Made { folder: "/p/org-#1".into(), cloned, failed: (0..failed).map(|i| (format!("r{i}"), "gone".into())).collect(), stopped };
        assert_eq!(outcome(&made(1, 0, false)), (Tone::Good, "Cloned 1 repository".into(), "/p/org-#1".into()));
        assert_eq!(outcome(&made(2, 0, true)).1, "Stopped after 2 repositories");
        let (tone, title, about) = outcome(&made(2, 5, false));
        assert_eq!((tone, title.as_str()), (Tone::Warn, "Cloned 2 repositories, 5 failed"));
        assert_eq!(about, "r0: gone\nr1: gone\nr2: gone\nand 2 more");
    }

    #[test]
    fn the_folder_is_named_after_the_organization() {
        let mut a = AddProject::new("/nowhere".into());
        a.source = Some(AddSource::Many);
        assert_eq!(a.target(), None);
        a.repos = text_editor::Content::with_text("o/r\nhttps://codeberg.org/forgejo");
        assert_eq!(a.target(), Some("/nowhere/forgejo-#1".into()));
        a.input = "mine".into();
        assert_eq!(a.target(), Some("/nowhere/mine-#1".into()));
        // While it clones, the folder it began with stays, though that is there by then.
        (a.cloning, a.cloning_into) = (Some(Default::default()), Some("/nowhere/other-#1".into()));
        assert_eq!(a.target(), Some("/nowhere/other-#1".into()));
    }

    #[test]
    fn clone_labels_are_short() {
        assert_eq!(super::clone_label("https://github.com/o/r.git"), "github.com/o/r");
        assert_eq!(super::clone_label("git@host:o/r.git"), "git@host:o/r");
    }
}
