//! Tools → Skills (`polaris/skills/` in the Electron app): the skills that an agent finds in a
//! project, by where they lie, and one of them beside the list. What lies in the project can be
//! edited, the rest is only shown. Polaris's own templates come last: a new skill can begin with
//! one of them.

use crate::app::*;
use crate::doc_view::{self, DocView, Tell};
use crate::icons::icon;
use crate::mention::title;
use crate::theme::Tokens;
use crate::ui;
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::{Column, Id, Row, column, container, markdown, row, space};
use iced::{Alignment, Color, Length, Padding, Task};
use polaris_core::docs::{Act, Sheet};
use polaris_core::model::{Project, ProviderKind};
use polaris_core::skills::{self, Homes, Kind, Saved, Skill, Starts};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// The field with the name of a new skill.
const NAME: Id = Id::new("skill-name");

/// The width of the list, the most that of the page beside it, and the least height of a source.
const LIST: f32 = 288.0;
const PAGE: f32 = 896.0;
const SOURCE: f32 = 448.0;

/// In a window narrower than this there is the list or one skill (`md:`).
const NARROW: f32 = 768.0;

/// A group with more skills than this begins folded.
const MANY: usize = 12;

/// A skill's file is not longer than this.
const MOST: u64 = 1_000_000;

struct Template {
    title: &'static str,
    id: &'static str,
    text: &'static str,
}

const TEMPLATES: [Template; 4] = [
    Template { title: "Frontend design review", id: "frontend-design-review", text: include_str!("../assets/skills/frontend-design-review.md") },
    Template { title: "Accessible components", id: "accessible-components", text: include_str!("../assets/skills/accessible-components.md") },
    Template { title: "Motion polish", id: "motion-polish", text: include_str!("../assets/skills/motion-polish.md") },
    Template { title: "UI states", id: "ui-states", text: include_str!("../assets/skills/ui-states.md") },
];

impl Template {
    fn about(&self) -> String {
        skills::head(self.text).unwrap_or_default().description
    }
}

#[derive(Clone, Debug)]
pub enum SkillMsg {
    /// The folders are looked through again.
    Look,
    /// What that look found.
    Found(u64, Arc<Vec<Skill>>),
    Project(String),
    Agent(ProviderKind),
    Filter(String),
    Fold(Kind),
    Pick(Pick),
    /// Back to the list, in a narrow window.
    List,
    /// How it is written, or how it reads.
    Source(bool),
    Act(Act),
    Save,
    Revert,
    /// The dialog for a new skill, which may begin with that template.
    New(Option<usize>),
    From(usize),
    Name(String),
    When(String),
    Folder(usize),
    Create,
    Close,
    /// The window is closed, whatever was not saved.
    Leave,
}

/// What can stand beside the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Skill(PathBuf),
    Template(usize),
}

#[derive(Default)]
pub struct Studio {
    /// The project whose skills are listed, and the agent that was picked.
    project: Option<String>,
    agent: Option<ProviderKind>,
    filter: String,
    found: Vec<Skill>,
    /// How often the folders were looked through, and whether that goes on.
    looks: u64,
    looking: bool,
    /// Groups that were folded or opened by hand.
    folds: HashMap<Kind, bool>,
    open: Option<Open>,
    /// What is open was picked by hand.
    picked: bool,
    /// Others that have changes which were not saved.
    aside: Vec<Open>,
    dialog: Option<Dialog>,
}

enum Dialog {
    New(New),
    /// "Close Polaris?"
    Leave,
}

/// What stands beside the list.
struct Open {
    pick: Pick,
    /// What was in its file. `None`: it could not be read.
    before: Option<String>,
    /// It is the project's, so it can be edited.
    own: bool,
    sheet: Sheet,
    changed: bool,
    /// How it reads, made of the text after so many edits.
    reads: (u64, crate::chat::Reply),
    source: bool,
    trouble: Option<Trouble>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Trouble {
    /// Something else is in the file by now. Saving it again writes over that.
    Changed,
    Failed,
}

/// A skill that is not there yet.
struct New {
    /// The template it begins with, counted from 1.
    from: usize,
    name: String,
    when: String,
    folder: usize,
    /// There is one of that name in that folder.
    taken: bool,
    failed: bool,
}

impl Open {
    fn new(pick: Pick, project: Option<&Path>) -> Open {
        let before = match &pick {
            Pick::Template(n) => Some(TEMPLATES[*n].text.to_owned()),
            Pick::Skill(path) => read(path),
        };
        let own = matches!(&pick, Pick::Skill(path) if before.is_some() && project.is_some_and(|dir| skills::is_inside(dir, path)));
        let text = before.as_deref().unwrap_or_default();
        let (sheet, reads) = (Sheet::plain(text), crate::chat::Reply::parse(skills::body(text)));
        Open { reads: (sheet.edits(), reads), sheet, pick, before, own, changed: false, source: own, trouble: None }
    }

    /// The text changed since it was last made ready to be read.
    fn read_again(&mut self) {
        if self.reads.0 != self.sheet.edits() {
            self.reads = (self.sheet.edits(), crate::chat::Reply::parse(skills::body(&self.sheet.text())));
        }
    }
}

fn read(path: &Path) -> Option<String> {
    std::fs::metadata(path).ok().filter(|file| file.is_file() && file.len() <= MOST)?;
    std::fs::read_to_string(path).ok()
}

impl New {
    /// Its file, from the project's folder on, once it has a name.
    fn file(&self) -> Option<PathBuf> {
        Some(skills::slug(&self.name)).filter(|slug| !slug.is_empty()).map(|slug| skills::new_file(self.folder, &slug))
    }

    fn is_ready(&self) -> bool {
        self.file().is_some() && !self.taken && !self.when.trim().is_empty()
    }
}

impl Studio {
    /// How many skills have changes that were not saved.
    pub fn unsaved(&self) -> usize {
        self.aside.len() + usize::from(self.open.as_ref().is_some_and(|open| open.changed))
    }

    fn is_unsaved(&self, path: &Path) -> bool {
        self.aside.iter().chain(self.open.iter().filter(|open| open.changed)).any(|open| matches!(&open.pick, Pick::Skill(p) if p == path))
    }

    pub fn asks(&self) -> bool {
        self.dialog.is_some()
    }

    /// The field the keys go to when the dialog opens.
    pub fn field(&self) -> Option<Id> {
        matches!(self.dialog, Some(Dialog::New(_))).then_some(NAME)
    }

    /// Whether the window has to stay for a question: what was edited and not saved would be
    /// gone.
    pub fn holds_the_window(&mut self) -> bool {
        let holds = self.unsaved() > 0;
        if holds {
            self.dialog = Some(Dialog::Leave);
        }
        holds
    }
}

impl App {
    /// The projects whose skills can be listed, the one that was used last first. What lies on
    /// another machine is not here to be read.
    fn skill_projects(&self) -> Vec<&Project> {
        let mut used: HashMap<&str, u64> = HashMap::new();
        for thread in &self.store.state.threads {
            let last = used.entry(&thread.project_id).or_default();
            *last = thread.updated_at.max(*last);
        }
        let mut projects: Vec<&Project> = self.store.state.projects.iter().filter(|p| !p.hidden && p.remote.is_none()).collect();
        projects.sort_by_key(|p| (p.computer, Reverse(used.get(p.id.as_str()).copied())));
        projects
    }

    fn skill_project(&self) -> Option<&Project> {
        self.studio.project.as_deref().and_then(|id| self.project(id))
    }

    /// The agents that are on this computer, and the one whose skills are listed: that which was
    /// picked, or the first that finds any.
    fn skill_agents(&self) -> (Vec<ProviderKind>, ProviderKind) {
        let agents: Vec<ProviderKind> = ProviderKind::ALL.into_iter().filter(|p| self.provider_available(*p)).collect();
        let finds = |agent: &ProviderKind| self.studio.found.iter().any(|skill| skill.is_found_by(*agent));
        let picked = self.studio.agent.filter(|agent| agents.contains(agent));
        let agent = picked.or_else(|| agents.iter().copied().find(finds)).or(agents.first().copied()).unwrap_or(ProviderKind::Claude);
        (agents, agent)
    }

    /// The skills of one kind that the agent finds, by what they are called.
    fn skills_of(&self, agent: ProviderKind, kind: Kind) -> Vec<&Skill> {
        let mut found: Vec<&Skill> = self.studio.found.iter().filter(|skill| skill.kind == kind && skill.is_found_by(agent)).collect();
        found.sort_by_cached_key(|skill| title(skill.name(agent)).to_lowercase());
        found
    }

    /// Opens the page. What was left there unsaved is still there.
    pub(crate) fn go_skills(&mut self) -> Task<Msg> {
        if self.page != Page::Skills && self.studio.unsaved() == 0 {
            self.studio = Studio { looks: self.studio.looks, ..Studio::default() };
        }
        self.page = Page::Skills;
        self.look_for_skills()
    }

    /// Looks through the agents' folders, beside the window.
    fn look_for_skills(&mut self) -> Task<Msg> {
        if self.skill_project().is_none() {
            self.studio.project = self.skill_projects().first().map(|p| p.id.clone());
        }
        let project = self.skill_project().map(|p| p.path.clone());
        let studio = &mut self.studio;
        (studio.looks, studio.looking) = (studio.looks + 1, true);
        let look = studio.looks;
        let list = tokio::task::spawn_blocking(move || Arc::new(skills::list(&Homes::here(), project.as_deref())));
        Task::perform(list, move |found| Msg::Skill(SkillMsg::Found(look, found.unwrap_or_default())))
    }

    /// What is shown while nothing was picked: a skill of the project's own, or one of its
    /// repository, or a template.
    fn first_skill(&self) -> Pick {
        let (_, agent) = self.skill_agents();
        let own = [Kind::Project, Kind::Repository].into_iter().find_map(|kind| self.skills_of(agent, kind).first().map(|skill| skill.path.clone()));
        own.map_or(Pick::Template(0), Pick::Skill)
    }

    fn show_skill(&mut self, pick: Pick) {
        let project = self.skill_project().map(|p| p.path.clone());
        let studio = &mut self.studio;
        if studio.open.as_ref().is_some_and(|open| open.pick == pick) {
            return;
        }
        let next = match studio.aside.iter().position(|open| open.pick == pick) {
            Some(at) => studio.aside.remove(at),
            None => Open::new(pick, project.as_deref()),
        };
        let was = studio.open.replace(next);
        studio.aside.extend(was.filter(|open| open.changed));
    }

    /// The folders were looked through: what is shown is what is there now, but for what is
    /// being edited.
    fn skills_found(&mut self) {
        let studio = &self.studio;
        let there = |path: &Path| studio.found.iter().any(|skill| skill.path == path);
        let stays = studio.open.as_ref().is_some_and(|open| open.changed || studio.picked || matches!(&open.pick, Pick::Skill(path) if there(path)));
        if !stays {
            let first = self.first_skill();
            return self.show_skill(first);
        }
        let project = self.skill_project().map(|p| p.path.clone());
        if let Some(open) = self.studio.open.as_mut().filter(|open| !open.changed)
            && let Pick::Skill(path) = &open.pick
            && read(path) != open.before
        {
            *open = Open { source: open.source, ..Open::new(open.pick.clone(), project.as_deref()) };
        }
    }

    pub(crate) fn skill_update(&mut self, msg: SkillMsg) -> Task<Msg> {
        match msg {
            SkillMsg::Look => return self.look_for_skills(),
            SkillMsg::Found(look, found) if look == self.studio.looks => {
                (self.studio.found, self.studio.looking) = (Arc::unwrap_or_clone(found), false);
                self.skills_found();
            }
            SkillMsg::Found(..) => {}
            SkillMsg::Project(id) => {
                let was = self.studio.open.take().filter(|open| open.changed);
                self.studio.aside.extend(was);
                self.studio.found.clear();
                (self.studio.project, self.studio.picked) = (Some(id), false);
                return self.look_for_skills();
            }
            SkillMsg::Agent(agent) => {
                (self.studio.agent, self.studio.picked) = (Some(agent), false);
                let first = self.first_skill();
                self.show_skill(first);
            }
            SkillMsg::Filter(words) => self.studio.filter = words,
            SkillMsg::Fold(kind) => {
                let folded = self.group_folded(kind);
                self.studio.folds.insert(kind, !folded);
            }
            SkillMsg::Pick(pick) => {
                self.studio.picked = true;
                self.show_skill(pick);
            }
            SkillMsg::List => self.studio.picked = false,
            SkillMsg::New(from) => {
                let (_, agent) = self.skill_agents();
                let folder = usize::from(agent != ProviderKind::Claude);
                self.studio.dialog = Some(Dialog::New(New { from: 0, name: String::new(), when: String::new(), folder, taken: false, failed: false }));
                return self.skill_update(SkillMsg::From(from.map_or(0, |n| n + 1)));
            }
            SkillMsg::Close => self.studio.dialog = None,
            SkillMsg::Leave => {
                self.studio = Studio::default();
                self.files.let_go();
                return self.update_inner(Msg::CloseWindow);
            }
            SkillMsg::From(..) | SkillMsg::Name(..) | SkillMsg::When(..) | SkillMsg::Folder(..) | SkillMsg::Create => return self.new_skill(msg),
            SkillMsg::Source(..) | SkillMsg::Act(..) | SkillMsg::Save | SkillMsg::Revert => return self.skill_written(msg),
        }
        Task::none()
    }

    /// What is done to the skill beside the list.
    fn skill_written(&mut self, msg: SkillMsg) -> Task<Msg> {
        let project = self.skill_project().map(|p| p.path.clone());
        let Some(open) = &mut self.studio.open else { return Task::none() };
        match msg {
            SkillMsg::Source(source) => {
                open.read_again();
                open.source = source;
            }
            SkillMsg::Act(act) => {
                // What cannot be edited can be marked and copied all the same.
                let looks = matches!(act, Act::To { .. } | Act::Mark { .. } | Act::Step { .. } | Act::All | Act::Shut);
                if (open.own || looks) && open.sheet.act(act, Instant::now()) {
                    open.changed = open.before.as_deref() != Some(&open.sheet.text());
                }
            }
            SkillMsg::Revert => *open = Open { source: open.source, ..Open::new(open.pick.clone(), project.as_deref()) },
            SkillMsg::Save if open.changed => {
                let (Pick::Skill(path), Some(before)) = (&open.pick, &open.before) else { return Task::none() };
                let text = open.sheet.text();
                match skills::save(path, before, &text, open.trouble == Some(Trouble::Changed)) {
                    Saved::Done => {
                        (open.before, open.changed, open.trouble) = (Some(text), false, None);
                        return self.look_for_skills();
                    }
                    Saved::Changed => open.trouble = Some(Trouble::Changed),
                    Saved::Failed(_) => open.trouble = Some(Trouble::Failed),
                }
            }
            _ => {}
        }
        Task::none()
    }

    /// What is done in the dialog for a new one.
    fn new_skill(&mut self, msg: SkillMsg) -> Task<Msg> {
        let project = self.skill_project().map(|p| p.path.clone());
        let (Some(Dialog::New(new)), Some(project)) = (&mut self.studio.dialog, project) else { return Task::none() };
        match msg {
            SkillMsg::From(from) => {
                new.from = from;
                if let Some(template) = from.checked_sub(1).and_then(|n| TEMPLATES.get(n)) {
                    (new.name, new.when) = (template.id.to_owned(), template.about());
                }
            }
            SkillMsg::Name(name) => new.name = name,
            SkillMsg::When(when) => new.when = when,
            SkillMsg::Folder(folder) => new.folder = folder,
            SkillMsg::Create => {
                let Some(file) = new.file().filter(|_| new.is_ready()) else { return Task::none() };
                let text = new.from.checked_sub(1).and_then(|n| TEMPLATES.get(n)).map_or("", |template| template.text);
                match skills::create(&project, &file, &skills::document(&skills::slug(&new.name), &new.when, text)) {
                    Ok(path) => {
                        (self.studio.dialog, self.studio.picked) = (None, true);
                        self.show_skill(Pick::Skill(path));
                        return self.look_for_skills();
                    }
                    Err(_) => new.failed = true,
                }
                return Task::none();
            }
            _ => {}
        }
        (new.taken, new.failed) = (new.file().is_some_and(|file| project.join(file).exists()), false);
        Task::none()
    }

    fn group_folded(&self, kind: Kind) -> bool {
        let (_, agent) = self.skill_agents();
        let skills = self.skills_of(agent, kind);
        let shown = |skill: &&Skill| self.studio.open.as_ref().is_some_and(|open| matches!(&open.pick, Pick::Skill(path) if *path == skill.path));
        self.studio.filter.trim().is_empty() && self.studio.folds.get(&kind).copied().unwrap_or(skills.len() > MANY && !skills.iter().any(shown))
    }

    // ------------------------------------------------------------------------- the page

    pub(crate) fn skills_page(&self, t: Tokens) -> El<'_> {
        let on = |msg: SkillMsg| Msg::Skill(msg);
        let look = ui::IconBtn::new("refresh-cw").small().on((!self.studio.looking).then(|| on(SkillMsg::Look)));
        let look = look.el(t, if self.studio.looking { "Scanning for skills" } else { "Rescan skills" }, None, ui::Position::Bottom);
        let new = ui::btn("New skill").icon("plus").small().primary().on_maybe(self.skill_project().map(|_| on(SkillMsg::New(None)))).el(t);
        let bar = row![look, new].spacing(8).align_y(Alignment::Center);
        if self.skill_project().is_none() {
            let words = text("Add a project to see and write its skills.").size(t.s(14.0)).color(t.muted_foreground);
            return self.with_tool_bar(t, bar.into(), container(words).center(Length::Fill).into());
        }
        let room = self.window.width - if self.sidebar_hidden() { 0.0 } else { SIDEBAR_WIDTH + 1.0 };
        let narrow = self.window.width < NARROW;
        let body: El<'_> = if narrow {
            if self.studio.picked { self.skill_beside(t, room, true) } else { self.skill_list(t, None) }
        } else {
            let line = container(space().width(1).height(Length::Fill)).style(move |_| surface(crate::theme::edge(t.background, t.border), Color::TRANSPARENT, 0.0));
            row![self.skill_list(t, Some(t.s(LIST))), line, self.skill_beside(t, room - t.s(LIST) - 1.0, false)].into()
        };
        self.with_tool_bar(t, bar.into(), body)
    }

    /// The skills by where they lie, and the templates (`SkillList.tsx`).
    fn skill_list(&self, t: Tokens, width: Option<f32>) -> El<'_> {
        let studio = &self.studio;
        let (agents, agent) = self.skill_agents();
        // What is open is lit, where it can be seen beside the list.
        let lit = |pick: &Pick| width.is_some() && studio.open.as_ref().is_some_and(|open| open.pick == *pick);
        let mut top = column![].spacing(12);
        let mut picks = Row::new().spacing(8);
        if let Some(project) = self.skill_project() {
            let all: Vec<Choice<String>> = self.skill_projects().into_iter().map(|p| Choice { it: p.id.clone(), name: p.name.clone() }).collect();
            let now = Choice { it: project.id.clone(), name: project.name.clone() };
            picks = picks.push(ui::select(t, all, Some(now), |pick| Msg::Skill(SkillMsg::Project(pick.it))).width(Length::Fill));
        }
        if !agents.is_empty() {
            let choice = |agent: ProviderKind| Choice { it: agent, name: agent.label().to_owned() };
            picks = picks.push(ui::select(t, agents.into_iter().map(choice).collect::<Vec<_>>(), Some(choice(agent)), |pick| Msg::Skill(SkillMsg::Agent(pick.it))).width(Length::Fill));
        }
        top = top.push(picks);
        let field = crate::fields::input("Filter skills", &studio.filter, |words| Msg::Skill(SkillMsg::Filter(words)), |i| i.font(uifont::current()).size(t.s(13.0)).padding(0).style(move |_, status| ui::bare_style(t, status)));
        let clear = (!studio.filter.is_empty()).then(|| ui::icon_btn_small(t, "x", "Clear", Msg::Skill(SkillMsg::Filter(String::new()))));
        let field = row![icon("search", t.s(14.0), ui::fade(t.muted_foreground, 0.7)), field].push(clear).spacing(8).align_y(Alignment::Center);
        let ground = if t.dark { Color { a: 0.035, ..Color::WHITE } } else { t.card };
        top = top.push(container(field).center_y(t.s(ui::CONTROL)).padding(Padding { left: 10.0, right: 2.0, ..Padding::ZERO }).width(Length::Fill).style(move |_| surface(ground, crate::theme::edge(ground, t.input), ui::RADIUS)));

        let words = studio.filter.trim().to_lowercase();
        let fits = |skill: &&Skill| [skill.name(agent).to_lowercase(), title(skill.name(agent)).to_lowercase(), skill.head.description.to_lowercase()].iter().any(|text| text.contains(&words));
        let mut list = Column::new().spacing(2);
        let mut any = false;
        for kind in Kind::ALL {
            let skills: Vec<&Skill> = self.skills_of(agent, kind).into_iter().filter(fits).collect();
            if skills.is_empty() {
                continue;
            }
            let folded = self.group_folded(kind);
            list = list.push(group_head(t, kind, skills.len(), folded, any));
            any = true;
            if !folded {
                list = list.extend(skills.into_iter().map(|skill| {
                    let about = skill.head.description.lines().next().unwrap_or_default().to_owned();
                    let ink = if skill.is_off(agent) { t.muted_foreground } else { t.foreground };
                    let pick = Pick::Skill(skill.path.clone());
                    line(t, title(skill.name(agent)), about, ink, studio.is_unsaved(&skill.path), lit(&pick), pick)
                }));
            }
        }
        if !any {
            let why = match (studio.looking && studio.found.is_empty(), words.is_empty()) {
                (true, _) => "Looking for skills…",
                (_, false) => "No skill matches that filter.",
                _ => "This provider reports no skills here yet.",
            };
            list = list.push(container(text(why).size(t.s(14.0)).line_height(1.43).color(t.muted_foreground)).padding([6, 10]));
        }
        list = list.push(container(ui::line(t)).padding([10, 0]));
        list = list.push(container(text("Templates from Polaris").size(t.s(11.0)).font(uifont::medium()).color(ui::fade(t.muted_foreground, 0.8))).padding([4, 10]));
        list = list.extend(TEMPLATES.iter().enumerate().map(|(n, template)| line(t, template.title.to_owned(), template.id.to_owned(), t.foreground, false, lit(&Pick::Template(n)), Pick::Template(n))));
        let list = container(list).padding(Padding { top: 0.0, right: 12.0, bottom: 12.0, left: 12.0 });
        let page = column![container(top).padding(Padding { top: 12.0, right: 12.0, bottom: 10.0, left: 12.0 }), container(smooth(t, list, key_of(&"skills"), false)).height(Length::Fill)];
        container(page).width(width.map_or(Length::Fill, Length::Fixed)).height(Length::Fill).into()
    }

    /// What was picked in the list (`SkillDetail.tsx`), in a page so wide.
    fn skill_beside(&self, t: Tokens, room: f32, alone: bool) -> El<'_> {
        let Some(open) = &self.studio.open else { return space().width(Length::Fill).height(Length::Fill).into() };
        let on = |msg: SkillMsg| Msg::Skill(msg);
        // One block, so that the text keeps its place, and the focus, whatever comes or goes here.
        let mut top = Column::new().spacing(16);
        if alone {
            top = top.push(ui::btn("All skills").icon("arrow-left").small().ghost().on(on(SkillMsg::List)).el(t));
        }
        top = match &open.pick {
            Pick::Template(n) => {
                let template = &TEMPLATES[*n];
                let add = ui::btn("Add to project").icon("plus").small().primary().on_maybe(self.skill_project().map(|_| on(SkillMsg::New(Some(*n)))));
                top.push(head(t, template.title.to_owned(), vec!["Template"], template.id.to_owned(), vec![add.el(t)])).push(about(t, &template.about()))
            }
            Pick::Skill(path) => {
                let (_, agent) = self.skill_agents();
                let skill = self.studio.found.iter().find(|skill| skill.path == *path);
                // A file that is not in the list is known by its folder.
                let folder = path.parent().and_then(Path::file_name).map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                let name = skill.map_or(folder, |skill| skill.name(agent).to_owned());
                let mut signs: Vec<&'static str> = skill.map(|skill| label(skill.kind)).into_iter().collect();
                if let Some(skill) = skill {
                    signs.extend(skill.is_off(agent).then_some("Off"));
                    signs.extend(match skill.starts(agent) {
                        Starts::User => Some("You start it"),
                        Starts::Agent => Some("Agent only"),
                        Starts::Anyone => None,
                    });
                }
                // Codex asks for its skills by a sign of its own. (The composer takes that for every agent.)
                let command = format!("{}{name}", if agent == ProviderKind::Codex { '$' } else { '/' });
                let copied = self.copied.as_deref() == Some(command.as_str());
                let copy = if copied { "Copied".to_owned() } else { format!("Copy {command}") };
                let mut buttons = vec![ui::btn(copy).icon(if copied { "check" } else { "copy" }).small().on(Msg::CopyText(command)).el(t)];
                if open.own {
                    if open.changed {
                        buttons.push(ui::btn("Revert").small().ghost().on(on(SkillMsg::Revert)).el(t));
                    }
                    buttons.push(ui::btn("Save").small().primary().on_maybe(open.changed.then(|| on(SkillMsg::Save))).el(t));
                }
                top = top.push(head(t, title(&name), signs, self.skill_place(path), buttons));
                match skill.map(|skill| skill.head.description.as_str()).filter(|words| !words.is_empty()) {
                    Some(words) => top.push(about(t, words)),
                    None => top,
                }
            }
        };
        if let Some(trouble) = open.trouble {
            let words = match trouble {
                Trouble::Changed => "The file was changed by something else since you opened it. Save again to write over that, or revert to see it.",
                Trouble::Failed => "The file could not be saved. Your edits are still here.",
            };
            top = top.push(text(words).size(t.s(14.0)).line_height(1.43).color(t.error_text));
        }
        let own = matches!(&open.pick, Pick::Skill(path) if self.skill_project().is_some_and(|p| path.starts_with(&p.path)));
        let (view, key) = if open.before.is_none() {
            let words = column![
                text("This SKILL.md could not be read.").size(t.s(14.0)).font(uifont::medium()).color(t.foreground),
                text("It may have been moved or deleted since the provider last listed its skills.").size(t.s(14.0)).line_height(1.43).color(t.muted_foreground),
                ui::btn("Rescan skills").icon("refresh-cw").small().on(on(SkillMsg::Look)).el(t),
            ];
            (frame(t, words.spacing(10), [20, 24]), "none")
        } else {
            let note = match (&open.pick, open.own, open.source) {
                (Pick::Template(_), ..) => "",
                (_, true, true) => "In this project, so you can edit it here.",
                (_, true, false) if open.changed => "Showing your unsaved edits.",
                (_, true, false) => "In this project; switch to Source to edit.",
                _ if own => "A link in this project leads out of it to this file, so it is shown read-only.",
                _ => "Outside this project, so it is shown read-only.",
            };
            let ways = [("Preview", false), ("Source", true)].map(|(word, source)| (word.into(), None, open.source == source, Some(on(SkillMsg::Source(source)))));
            top = top.push(row![text(note).size(t.s(12.0)).line_height(1.4).color(t.muted_foreground).width(Length::Fill), ui::segments(t, ways)].spacing(12).align_y(Alignment::Center));
            if open.source {
                let source = DocView::new(t, &open.sheet, move |tell| match tell {
                    Tell::Act(act) => Msg::Skill(SkillMsg::Act(act)),
                    Tell::Save => Msg::Skill(SkillMsg::Save),
                    Tell::Open(address) => Msg::LinkClicked(address),
                    Tell::Choose(_) | Tell::Pick | Tell::Above => Msg::Nothing,
                });
                let source = if open.own { source } else { source.fixed() };
                (frame(t, source.least(t.s(SOURCE) - 34.0), [16, 16]), "source")
            } else if open.reads.1.content.items().is_empty() {
                (frame(t, text("This SKILL.md has no text yet.").size(t.s(14.0)).color(t.muted_foreground), [20, 24]), "text")
            } else {
                // (The window has an edge of its own.)
                let width = (room - 2.0).min(t.s(PAGE)) - 2.0 * 24.0 - 2.0 * 24.0;
                let folder = match &open.pick {
                    Pick::Skill(path) => path.parent().map(Path::to_owned),
                    Pick::Template(_) => None,
                };
                let viewer = CopyViewer::new(t, self.copied.as_deref()).card(&self.blocks, &open.reads.1, width).within(folder);
                (frame(t, markdown::view_with(open.reads.1.content.items(), crate::chat::md_settings(t), &viewer), [20, 24]), "text")
            }
        };
        let page = container(column![top, view].spacing(16).max_width(t.s(PAGE))).center_x(Length::Fill).padding(24);
        // What is typed stays in sight.
        let seek = (key == "source").then(|| crate::anim::Seek { n: open.sheet.moves(), names: vec![doc_view::CARET], ring: None, still: true });
        let name = match &open.pick {
            Pick::Skill(path) => key_of(&(path, key)),
            Pick::Template(n) => key_of(&("template", n, key)),
        };
        container(smooth_seek(t, page, name, seek)).width(Length::Fill).height(Length::Fill).into()
    }

    /// Where a file lies: from the project's folder on, or from the home folder.
    fn skill_place(&self, path: &Path) -> String {
        let below = |dir: &Path| path.strip_prefix(dir).ok().map(|rest| rest.display().to_string());
        let inside = self.skill_project().and_then(|p| below(&p.path));
        let place = inside.or_else(|| below(&polaris_core::platform::home()).map(|rest| format!("~/{rest}"))).unwrap_or_else(|| path.display().to_string());
        if cfg!(windows) { place.replace('\\', "/") } else { place }
    }

    pub(crate) fn skill_dialog(&self, t: Tokens) -> Option<El<'_>> {
        let on = |msg: SkillMsg| Msg::Skill(msg);
        let cancel = ui::btn("Cancel").ghost().on(on(SkillMsg::Close)).el(t);
        let new = match self.studio.dialog.as_ref()? {
            Dialog::New(new) => new,
            Dialog::Leave => {
                let what = match self.studio.unsaved() {
                    1 => "One skill has changes that were not saved.".to_owned(),
                    n => format!("{n} skills have changes that were not saved."),
                };
                let head = column![
                    text("Close Polaris without saving?").size(t.s(18.0)).font(uifont::semibold()).color(t.foreground),
                    text(what).size(t.s(14.0)).line_height(1.45).color(t.muted_foreground),
                ];
                let buttons = row![cancel, ui::btn("Close without saving").danger().on(on(SkillMsg::Leave)).el(t)].spacing(8);
                return Some(ui::alert(t, self.window, head.spacing(8), buttons));
            }
        };
        let name = |words: &'static str| text(words).size(t.s(14.0)).font(uifont::medium()).color(t.foreground);
        let quiet = |words: &'static str| text(words).size(t.s(12.0)).line_height(1.4).color(t.muted_foreground);
        let field = |i: iced::widget::TextInput<'static, Msg>| i.font(uifont::current()).size(t.s(14.0)).padding([7, 10]).width(Length::Fill).on_submit(on(SkillMsg::Create)).style(move |_, status| ui::field_style(t, status));

        let from: Vec<Choice<usize>> = std::iter::once("A blank skill").chain(TEMPLATES.iter().map(|template| template.title)).enumerate().map(|(it, name)| Choice { it, name: name.to_owned() }).collect();
        let now = from[new.from].clone();
        let from = column![name("Start from"), ui::select(t, from, Some(now), |pick| Msg::Skill(SkillMsg::From(pick.it))).width(Length::Fill)].spacing(6);
        let file = new.file().map(|file| file.display().to_string().replace('\\', "/"));
        let under = match file {
            Some(file) if new.taken => text(format!("{file} already exists.")).color(t.error_text),
            Some(file) => text(file).color(t.muted_foreground),
            None => text("Letters and numbers; spaces become hyphens.").color(t.muted_foreground),
        };
        let under = under.size(t.s(12.0)).line_height(1.4).font(uifont::code_font()).wrapping(Wrapping::WordOrGlyph);
        let called = column![name("Name"), crate::fields::input("", &new.name, |words| Msg::Skill(SkillMsg::Name(words)), move |i| field(i.id(NAME))), under].spacing(6);
        let when = column![name("When to use it"), crate::fields::input(" ", &new.when, |words| Msg::Skill(SkillMsg::When(words)), field), quiet("Agents read this to decide when the skill applies.")].spacing(6);
        let folders: Vec<Choice<usize>> = skills::NEW.iter().enumerate().map(|(it, (_, name))| Choice { it, name: (*name).to_owned() }).collect();
        let now = folders[new.folder].clone();
        let folder = column![name("Folder"), ui::select(t, folders, Some(now), |pick| Msg::Skill(SkillMsg::Folder(pick.it))).width(Length::Fill)].spacing(6);
        let failed = new.failed.then(|| text("The skill could not be written. Check that the project folder is writable.").size(t.s(14.0)).line_height(1.43).color(t.error_text));
        let body = column![from, called, when, folder].push(failed).spacing(16);
        let create = ui::btn("Create skill").primary().on_maybe(new.is_ready().then(|| on(SkillMsg::Create))).el(t);
        let note = "Writes a SKILL.md into this project. Agents pick it up the next time they scan for skills.";
        Some(ui::over(t, ui::dialog(t, 512.0, "New skill", note, Some(body.into()), vec![cancel, create]), on(SkillMsg::Close)))
    }
}

/// A row of a drop-down.
#[derive(Clone, Debug, PartialEq)]
struct Choice<T> {
    it: T,
    name: String,
}

impl<T> std::fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

/// Where the skills of a group lie.
fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Project => "This project",
        Kind::Repository => "Repository",
        Kind::Personal => "Personal",
        Kind::System => "Built into the provider",
    }
}

/// The line over a group, which folds it.
fn group_head<'a>(t: Tokens, kind: Kind, count: usize, folded: bool, spaced: bool) -> El<'a> {
    let ink = ui::fade(t.muted_foreground, 0.8);
    let words = |words: String| text(words).size(t.s(11.0)).font(uifont::medium()).color(ink).wrapping(Wrapping::None);
    let line = row![icon(if folded { "chevron-right" } else { "chevron-down" }, t.s(12.0), ink), words(label(kind).into()), space().width(Length::Fill), words(count.to_string())];
    let line = container(line.spacing(4).align_y(Alignment::Center)).padding(Padding { top: 4.0, right: 10.0, bottom: 4.0, left: 6.0 }).width(Length::Fill);
    let head = crate::chat::quiet(line, Msg::Skill(SkillMsg::Fold(kind)), ui::fade(t.accent, 0.6), 6.0);
    container(head).padding(Padding { top: if spaced { 12.0 } else { 0.0 }, ..Padding::ZERO }).into()
}

/// A row of the list: what it is called, and under it what it is for.
fn line<'a>(t: Tokens, name: String, about: String, ink: Color, unsaved: bool, on: bool, pick: Pick) -> El<'a> {
    let name = crate::fit::fit(name, t.s(14.0)).color(ink).line(t.s(20.0));
    let dot = unsaved.then(|| container(space().width(t.s(6.0)).height(t.s(6.0))).style(move |_| surface(t.primary, Color::TRANSPARENT, 3.0)));
    let mut words = column![row![container(name).width(Length::Fill)].push(dot).spacing(8).align_y(Alignment::Center)];
    if !about.is_empty() {
        words = words.push(crate::fit::fit(about, t.s(12.0)).color(t.muted_foreground).line(t.s(16.0)));
    }
    let face = container(words).padding([6, 10]).width(Length::Fill);
    crate::chat::quiet(face, Msg::Skill(SkillMsg::Pick(pick)), ui::fade(t.accent, 0.6), 8.0).selected(on, t.accent, None).into()
}

/// What is shown over a skill's text: its name, some signs, where it lies, and what can be done.
fn head<'a>(t: Tokens, title: String, signs: Vec<&'static str>, place: String, buttons: Vec<El<'a>>) -> El<'a> {
    let line = crate::theme::edge(t.background, t.border);
    let sign = |word: &'static str| -> El<'a> {
        container(text(word).size(t.s(11.0)).font(uifont::medium()).color(t.foreground).wrapping(Wrapping::None)).center_y(t.s(18.0)).padding([0, 6]).style(move |_| surface(Color::TRANSPARENT, line, 5.0)).into()
    };
    let name = text(title).size(t.s(18.0)).line_height(1.4).font(uifont::semibold()).color(t.foreground).wrapping(Wrapping::WordOrGlyph);
    let name = Row::new().push(name).extend(signs.into_iter().map(sign)).spacing(8).align_y(Alignment::Center).wrap().vertical_spacing(4);
    let place = crate::fit::fit(place, t.s(12.0)).font(uifont::code_font()).color(t.muted_foreground).line(t.s(18.0)).keep_end();
    row![column![name, place].spacing(2).width(Length::Fill), Row::with_children(buttons).spacing(6).align_y(Alignment::Center)].spacing(12).into()
}

fn about<'a>(t: Tokens, words: &str) -> El<'a> {
    text(words.to_owned()).size(t.s(14.0)).line_height(1.5).color(t.muted_foreground).wrapping(Wrapping::WordOrGlyph).into()
}

/// The box a skill's text stands in.
fn frame<'a>(t: Tokens, content: impl Into<El<'a>>, padding: [u16; 2]) -> El<'a> {
    let line = crate::theme::edge(t.background, t.border);
    container(content).padding(padding).width(Length::Fill).style(move |_| surface(Color::TRANSPARENT, line, 12.0)).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alone::{self, Hand};

    #[test]
    fn skills_are_written_and_saved() {
        alone::run("skills_view::tests::the_page_from_the_first_look_on");
    }

    fn write(dir: &Path, words: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let file = dir.join("SKILL.md");
        std::fs::write(&file, words).unwrap();
        file
    }

    #[ignore = "skills_are_written_and_saved runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn the_page_from_the_first_look_on() {
        let Some(dir) = alone::folder() else { return };
        let folder = dir.join("repository").join("app");
        std::fs::create_dir_all(dir.join("repository").join(".git")).unwrap();
        write(&folder.join(".claude/skills/tides"), "---\nname: tides\ndescription: When the water comes\n---\nLook it up.");
        write(&folder.join(".claude/skills/berths"), "Which are free.");
        let above = write(&dir.join("repository/.agents/skills/harbor"), "---\nname: harbor\ndescription: For all of it\n---\nBe careful.");

        let (mut app, _) = App::new();
        app.window = iced::Size::new(1366.0, 768.0);
        let mut hand = Hand::new().await;
        let id = app.store.add_project(&folder).unwrap();
        let project = app.project(&id).unwrap().path.clone();
        let go = app.update(Msg::GoSkills);
        assert!(app.studio.looking && app.page == Page::Skills);
        alone::see_through(&mut app, go).await;
        assert_eq!((app.studio.looking, app.studio.project.as_deref(), app.skill_agents().1), (false, Some(id.as_str()), ProviderKind::Claude));

        // The project's first one is there to be edited, known by its folder.
        let open = |app: &App| app.studio.open.as_ref().map(|open| (open.pick.clone(), open.own, open.source, open.changed)).unwrap();
        let Pick::Skill(first) = open(&app).0 else { panic!("a template") };
        assert!(first.ends_with("berths/SKILL.md") && open(&app).1 && open(&app).2);

        // What is typed is saved with Ctrl+S, and only then.
        let with = |key: &str| format!("{}+{key}", crate::keys::COMMAND);
        hand.look(&mut app);
        hand.focus(&app, doc_view::ID);
        hand.keys(&mut app, &with("end"));
        hand.types(&mut app, "\n  - north\n");
        assert_eq!((app.studio.unsaved(), std::fs::read_to_string(&first).unwrap().as_str()), (1, "Which are free."));
        hand.keys(&mut app, &with("s"));
        assert_eq!((app.studio.unsaved(), std::fs::read_to_string(&first).unwrap().as_str()), (0, "Which are free.\n  - north\n  "));
        // Escape gives the keys back to the app.
        hand.keys(&mut app, "escape");
        hand.keys(&mut app, &with("b"));
        assert!(app.sidebar_hidden() && !open(&app).3);
        hand.keys(&mut app, &with("b"));

        // Somebody else was faster: saving says so, and writes over it only when it is asked again.
        hand.focus(&app, doc_view::ID);
        hand.types(&mut app, "south");
        std::fs::write(&first, "Theirs.").unwrap();
        hand.keys(&mut app, &with("s"));
        assert_eq!((app.studio.open.as_ref().unwrap().trouble, std::fs::read_to_string(&first).unwrap().as_str()), (Some(Trouble::Changed), "Theirs."));
        hand.keys(&mut app, &with("s"));
        assert_eq!((app.studio.open.as_ref().unwrap().trouble, std::fs::read_to_string(&first).unwrap().ends_with("south")), (None, true));

        // Edits stay while another one is looked at, and the window asks before it goes.
        hand.types(&mut app, "!");
        drop(app.update(Msg::Skill(SkillMsg::Pick(Pick::Skill(project.join(".claude/skills/tides/SKILL.md"))))));
        assert_eq!((open(&app).3, app.studio.unsaved(), app.studio.is_unsaved(&first)), (false, 1, true));
        drop(app.update(Msg::GoHome));
        drop(app.update(Msg::CloseWindow));
        assert!(app.page == Page::Skills && app.modal_open() && !app.closing && crate::leave::STAYED.get() == 1);
        hand.keys(&mut app, "escape");
        assert!(!app.modal_open() && app.studio.unsaved() == 1);
        drop(app.update(Msg::Skill(SkillMsg::Pick(Pick::Skill(first.clone())))));
        assert!(open(&app).3 && app.studio.open.as_ref().unwrap().sheet.text().ends_with("south!"));
        drop(app.update(Msg::Skill(SkillMsg::Revert)));
        assert_eq!((app.studio.unsaved(), app.studio.open.as_ref().unwrap().sheet.text().ends_with("south")), (0, true));

        // One that lies above the project is only shown.
        drop(app.update(Msg::Skill(SkillMsg::Agent(ProviderKind::Codex))));
        let Pick::Skill(shown) = open(&app).0 else { panic!("a template") };
        assert!(shown.ends_with("harbor/SKILL.md") && !open(&app).1 && !open(&app).2);
        drop(app.update(Msg::Skill(SkillMsg::Source(true))));
        hand.look(&mut app);
        hand.focus(&app, doc_view::ID);
        hand.types(&mut app, "x");
        hand.keys(&mut app, &with("a"));
        hand.keys(&mut app, &with("c"));
        assert_eq!((hand.board.0.take(), open(&app).3), (Some(std::fs::read_to_string(&above).unwrap()), false));

        // A new one from a template, in the folder the agent looks in.
        drop(app.update(Msg::Skill(SkillMsg::New(Some(3)))));
        let new = |app: &App| match &app.studio.dialog {
            Some(Dialog::New(new)) => (new.name.clone(), new.file(), new.is_ready()),
            _ => panic!("no dialog"),
        };
        assert_eq!(new(&app), ("ui-states".into(), Some(Path::new(".agents/skills").join("ui-states").join("SKILL.md")), true));
        drop(app.update(Msg::Skill(SkillMsg::Name("Tides & Berths".into()))));
        assert_eq!(new(&app).1, Some(Path::new(".agents/skills").join("tides-berths").join("SKILL.md")));
        drop(app.update(Msg::Skill(SkillMsg::When(" ".into()))));
        assert!(!new(&app).2, "nobody would know when it is for");
        drop(app.update(Msg::Skill(SkillMsg::When("Both at once".into()))));
        let made = app.update(Msg::Skill(SkillMsg::Create));
        alone::see_through(&mut app, made).await;
        let file = project.join(".agents/skills/tides-berths/SKILL.md");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!app.modal_open() && text.starts_with("---\nname: tides-berths\ndescription: \"Both at once\"\n---\n") && text.len() > 200, "{text}");
        assert_eq!((app.studio.open.as_ref().unwrap().sheet.text(), open(&app).1), (text, true));
        assert!(app.skills_of(ProviderKind::Codex, Kind::Project).iter().any(|skill| skill.folder == "tides-berths"));
        // Not a second time.
        drop(app.update(Msg::Skill(SkillMsg::New(None))));
        drop(app.update(Msg::Skill(SkillMsg::Name("tides berths".into()))));
        drop(app.update(Msg::Skill(SkillMsg::When("Again".into()))));
        assert!(!new(&app).2);
    }
}
