//! The thread details card (`ThreadDetailsCard.tsx`): it floats at the chat's top right with the
//! project and its folder, the branch, and what changed. The panel's Project tab, which tells the
//! same with room for more, is here too.

use crate::app::*;
use crate::diff_tab::{DiffMsg, Scope};
use crate::fit::fit;
use crate::icons::icon;
use crate::file_icons::file_icon;
use crate::panel::{PanelMsg, Surface, split_path, sub};
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, text};
use crate::view::*;
use iced::widget::{Column, Row, button, column, container, row, space};
use iced::{Alignment, Background, Border, Color, Length, Padding};
use polaris_core::git::GitInfo;
use polaris_core::model::*;
use polaris_core::ship::Standing;
use std::borrow::Cow;

/// Every row of the card is this high, and a line of a list that opens under one.
pub(crate) const ROW: f32 = 32.0;
pub(crate) const LINE: f32 = 28.0;
/// Changed files and commits listed in the Project tab; the Git tab has them all.
const FILES: usize = 6;
const COMMITS: usize = 3;
/// The space round a section's rows.
const SECTION: Padding = Padding { top: 8.0, right: 8.0, bottom: 10.0, left: 8.0 };

pub(crate) fn glyph<'a>(t: Tokens, name: &str, ink: Color) -> El<'a> {
    container(icon(name, t.s(16.0), ink)).center_x(t.s(16.0)).into()
}

pub(crate) fn label<'a>(t: Tokens, words: impl Into<Cow<'a, str>>, k: f32) -> El<'a> {
    fit(words, t.s(13.0)).font(uifont::medium()).color(fade(t.foreground, 0.8 * k)).width(Length::Fill).into()
}

/// A row's content at the card's measures: 32 px high, 10 px at its sides and between its parts.
pub(crate) fn face<'a>(t: Tokens, parts: Row<'a, Msg>) -> iced::widget::Container<'a, Msg> {
    container(parts.spacing(10).align_y(Alignment::Center)).center_y(t.s(ROW)).padding([0, 10]).width(Length::Fill)
}

/// A row that does something: it lights up under the pointer.
pub(crate) fn press<'a>(t: Tokens, parts: Row<'a, Msg>, msg: Option<Msg>) -> El<'a> {
    let lit = if msg.is_some() { t.accent } else { Color::TRANSPARENT };
    crate::anim::hover(button(face(t, parts)).padding(0).width(Length::Fill).on_press_maybe(msg).style(|_, _| button::Style::default()), lit, 10.0).into()
}

/// A line of a list that opened under a row.
pub(crate) fn line<'a>(t: Tokens, parts: Row<'a, Msg>, msg: Option<Msg>) -> El<'a> {
    let face = container(parts.spacing(10).align_y(Alignment::Center)).center_y(t.s(LINE)).padding([0, 10]).width(Length::Fill);
    let lit = if msg.is_some() { t.accent } else { Color::TRANSPARENT };
    crate::anim::hover(button(face).padding(0).width(Length::Fill).on_press_maybe(msg).style(|_, _| button::Style::default()), lit, 8.0).into()
}

/// A second button at a row's end, after a hairline.
pub(crate) fn tail<'a>(t: Tokens, content: impl Into<El<'a>>, msg: Option<Msg>) -> El<'a> {
    let rule = container(space().width(1).height(16)).style(move |_| surface(fade(t.foreground, 0.04), Color::TRANSPARENT, 0.0));
    let lit = if msg.is_some() { t.accent } else { Color::TRANSPARENT };
    row![rule, crate::anim::hover(button(content).padding(0).on_press_maybe(msg).style(|_, _| button::Style::default()), lit, 10.0)].align_y(Alignment::Center).into()
}

/// The narrow one with an icon.
pub(crate) fn more<'a>(t: Tokens, name: &str, hint: &'a str, msg: impl Into<Option<Msg>>) -> El<'a> {
    ui::tip(t, tail(t, container(icon(name, t.s(16.0), t.muted_foreground)).center(t.s(ROW)), msg.into()), hint, None, Position::Bottom)
}

/// Whether there is a row for a new pull request: not under one that is open, and not before the
/// repository is on a server. Until git has told how the branch stands, it is there.
fn offers_pull(open: Option<bool>, standing: Option<&Standing>) -> bool {
    open != Some(true) && standing.is_none_or(|s| s.remote.is_some())
}

/// The way to the dialog for a new pull request. It asks which repository, when the folder holds some.
pub(crate) fn new_pull<'a>(t: Tokens, p: &Project) -> El<'a> {
    let msg = Msg::NewPull(crate::new_pull::NewPullMsg::Open(Some(p.id.clone())));
    press(t, row![glyph(t, "git-pull-request", t.muted_foreground), label(t, "Create pull request", 1.0)], Some(msg))
}

/// "↑2 ↓1" for a branch that is ahead of or behind its upstream; nothing when it is level.
pub(crate) fn sync_words(ahead: usize, behind: usize) -> String {
    match (ahead, behind) {
        (0, 0) => String::new(),
        (a, 0) => format!("↑{a}"),
        (0, b) => format!("↓{b}"),
        (a, b) => format!("↑{a} ↓{b}"),
    }
}

impl App {
    pub(crate) fn details_card<'a>(&'a self, t: Tokens, p: &'a Project) -> El<'a> {
        let hair = fade(t.foreground, 0.04);
        // Workspace: the project, and its folder.
        let place = if p.remote.is_some() { self.location(p) } else { self.checkout_path(p).display().to_string() };
        let mut workspace = Column::new();
        workspace = workspace.push(ui::tip(t, face(t, row![glyph(t, "folder", t.muted_foreground), label(t, p.name.as_str(), 1.0)]), place, None, Position::Left));
        workspace = workspace.push(match p.remote {
            Some(_) => El::from(face(t, row![glyph(t, "link", t.muted_foreground), label(t, format!("Runs on {}", self.location(p)), 1.0)])),
            None => self.open_in_rows(t, p),
        });
        if p.remote.is_none() {
            workspace = workspace.push(self.script_rows(t, p));
        }
        let mut all = column![container(workspace).padding(SECTION)];

        // Version control: the branch, what to do with it, its pull request, the uncommitted changes.
        let git = match self.git.get(&p.id) {
            _ if p.remote.is_some() => None,
            Some(g) => Some(self.version_control(t, p, g)),
            None => self.bare_rows(t, p),
        };
        if let Some(git) = git {
            all = all.push(ui::rule_of(hair)).push(container(git).padding(SECTION));
        }

        // Lineage: the threads this one belongs with, and the agents it started.
        if let Some(lineage) = self.active_thread.as_deref().and_then(|id| self.thread(id)).and_then(|th| self.lineage_section(t, th)) {
            all = all.push(ui::rule_of(hair)).push(container(lineage).padding(SECTION));
        }
        // It ends short of the window's foot, and scrolls from there on (`ThreadDetailsCard.tsx`).
        let tallest = (self.window.height - 104.0).max(200.0);
        let all = container(smooth_fit(t, all, key_of(&("details", &self.active_thread)))).max_height(tallest);

        let bg = fade(t.card, 0.84);
        let card = container(all).padding(1).width(crate::chat::DETAILS).style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border { color: crate::theme::edge(bg, fade(t.foreground, 0.1)), width: 1.0, radius: 22.0.into() },
            ..Default::default()
        });
        solid(crate::winter::frost(card, 22.0).snow(8.0).key(crate::view::key_of(&"details")))
    }

    /// The rows about a project's repository, on the card and in the Project tab: the branch (a
    /// click lists the others), the step that comes next for it, its pull request, and the
    /// uncommitted changes.
    fn version_control<'a>(&'a self, t: Tokens, p: &'a Project, g: &'a GitInfo) -> Column<'a, Msg> {
        let facts = self.panel.git.get(&p.id);
        let branch = g.branch.clone().unwrap_or_else(|| "detached".into());
        let shown = if self.panel.switching { "Switching…".to_owned() } else { branch.clone() };
        let mut head = row![glyph(t, "git-branch", fade(t.muted_foreground, 0.7)), label(t, shown, 1.0)];
        let sync = self.standing(p).map(|s| sync_words(s.ahead, s.behind)).unwrap_or_default();
        if !sync.is_empty() {
            head = head.push(text(sync).size(t.s(11.0)).font(uifont::code_font()).color(t.muted_foreground));
        }
        let pick = (!self.panel.switching).then_some(Msg::Panel(PanelMsg::PickBranch));
        let chevron = if self.panel.picking { "chevron-up" } else { "chevron-down" };
        let mut git = Column::new().push(row![press(t, head, pick.clone()), more(t, chevron, "Switch branch", pick)].align_y(Alignment::Center));
        if self.panel.picking {
            let branches = facts.map(|f| f.branches.as_slice()).unwrap_or_default();
            let mut list = Column::new();
            if branches.is_empty() {
                list = list.push(container(text("No local branches").size(t.s(12.0)).color(t.muted_foreground)).padding([6, 10]));
            }
            for b in branches {
                let current = *b == branch;
                let parts = row![
                    container(icon("check", t.s(12.0), if current { t.primary_text } else { Color::TRANSPARENT })).center_x(t.s(16.0)),
                    fit(b.as_str(), t.s(12.0)).font(uifont::code_font()).color(fade(t.foreground, 0.8)).width(Length::Fill),
                ];
                list = list.push(line(t, parts, (!current).then(|| Msg::Panel(PanelMsg::Switch(p.id.clone(), b.clone())))));
            }
            git = git.push(container(smooth_fit(t, list, key_of(&("branches", &p.id)))).max_height(t.s(172.0)));
        }
        let (steps, proposes) = self.step_rows(t, p, g);
        git = git.push(steps);
        let (own, open) = self.own_pull_row(t, p).unzip();
        git = git.push(own);
        if !proposes && offers_pull(open, self.standing(p)) {
            git = git.push(new_pull(t, p));
        }
        let k = if g.files == 0 { 0.64 } else { 1.0 };
        let stat = |sign: char, n: String, ink: Color| text(format!("{sign}{n}")).size(t.s(11.0)).font(uifont::code_font()).color(fade(ink, k));
        git = git.push(press(
            t,
            row![glyph(t, "file-diff", fade(t.muted_foreground, k)), label(t, "Changes", k), row![stat('+', g.added.to_string(), t.added()), stat('-', g.removed.to_string(), t.removed())].spacing(4)],
            (g.files > 0).then(|| Msg::Diff(DiffMsg::Show(Scope::Uncommitted, None))),
        ));
        git
    }

    /// The panel's Project tab: what the card tells and offers, with room for more of it, so the
    /// card can be switched off. The folder, version control with each changed file, the last
    /// commits, and the project's threads.
    pub(crate) fn project_view<'a>(&'a self, t: Tokens, p: &'a Project) -> El<'a> {
        let quiet_ink = t.muted_foreground;
        let act = |name: &str, words: Cow<'a, str>, msg: Msg| press(t, row![glyph(t, name, quiet_ink), label(t, words, 1.0)], Some(msg));
        let open = |s: Surface| Msg::Panel(PanelMsg::Open(s));

        // Its name and folder, and what is special about it.
        let place = if p.remote.is_some() { self.location(p) } else { crate::add_project::tilde(self.checkout_path(p)) };
        let tools = row![
            ui::IconBtn::new("refresh-cw").small().on(Msg::Panel(PanelMsg::Refresh(p.id.clone()))).el(t, "Refresh", None, Position::Bottom),
            ui::IconBtn::new("ellipsis").small().on(Msg::OpenMenu(p.id.clone())).el(t, "Project actions", None, Position::Bottom),
        ];
        let name = row![fit(p.name.as_str(), t.s(15.0)).font(uifont::semibold()).color(t.foreground).width(Length::Fill), tools].spacing(8).align_y(Alignment::Center);
        let path = text(place).size(t.s(12.0)).font(uifont::code_font()).color(quiet_ink).wrapping(uifont::Wrapping::WordOrGlyph);
        let mut head = column![name, path].spacing(4);
        let marks = [(p.remote.is_some(), "Remote"), (p.computer, "Computer"), (p.isolated, "Isolated"), (p.hidden, "Hidden"), (p.remote.is_none() && *self.checkout_path(p) != p.path, "Worktree")];
        let marks: Vec<El<'a>> = marks.into_iter().filter(|(on, _)| *on).map(|(_, word)| ui::badge(t, word, quiet_ink)).collect();
        if !marks.is_empty() {
            head = head.push(Row::with_children(marks).spacing(4));
        }
        let mut col = column![container(head).padding(Padding { top: 2.0, right: 2.0, bottom: 6.0, left: 10.0 })];

        // The folder.
        if p.remote.is_none() {
            col = col.push(act("folder-open", format!("Open in {}", polaris_core::platform::file_manager(std::env::consts::OS)).into(), Msg::OpenFolder(p.id.clone())));
            col = col.push(act("terminal", "Open in terminal".into(), Msg::OpenTerminal(p.id.clone())));
            col = col.push(self.script_rows(t, p));
        }
        col = col.push(act("copy", "Copy path".into(), Msg::CopyPath(p.id.clone())));
        if p.remote.is_none() {
            col = col.push(act("files", "Browse files".into(), open(Surface::Files)));
        }

        // Version control.
        if p.remote.is_none() {
            col = col.push(sub(t, "Version control"));
            match self.git.get(&p.id) {
                Some(g) => col = self.repository(t, p, g, col),
                None => col = col.push(self.bare_rows(t, p).map_or_else(|| face(t, row![text("Not a git repository.").size(t.s(12.0)).color(quiet_ink)]).into(), El::from)),
            }
        }

        // Its threads.
        let threads = self.store.state.threads.iter().filter(|th| th.project_id == p.id && !th.messages.is_empty()).count();
        col = col.push(sub(t, "Threads"));
        col = col.push(act("square-pen", "New thread".into(), Msg::NewThread(p.id.clone())));
        let count = text(threads.to_string()).size(t.s(11.0)).font(uifont::code_font()).color(quiet_ink);
        col = col.push(press(t, row![glyph(t, "bot", quiet_ink), label(t, "Agents and threads", 1.0), count], Some(open(Surface::Agents))));
        col.into()
    }

    /// Version control in the Project tab: the card's rows, the first changed files, the ways to
    /// the pull requests and the repository's page, and the last commits.
    fn repository<'a>(&'a self, t: Tokens, p: &'a Project, g: &'a GitInfo, mut col: Column<'a, Msg>) -> Column<'a, Msg> {
        let quiet_ink = t.muted_foreground;
        let facts = self.panel.git.get(&p.id);
        let all_in_git = |words: String| press(t, row![space().width(t.s(16.0)), text(words).size(t.s(12.0)).color(quiet_ink)], Some(Msg::Panel(PanelMsg::Open(Surface::Git))));
        col = col.push(self.version_control(t, p, g));
        let changes = facts.map(|f| f.changes.as_slice()).unwrap_or_default();
        for f in changes.iter().take(FILES) {
            let (name, dir) = split_path(&f.path);
            let stat = |sign: char, n: usize, ink: Color| text(format!("{sign}{n}")).size(t.s(11.0)).font(uifont::code_font()).color(ink);
            let words = row![fit(name, t.s(12.0)).color(t.foreground), fit(dir, t.s(11.0)).color(fade(quiet_ink, 0.7)).width(Length::Fill)].spacing(6).align_y(Alignment::Center).width(Length::Fill);
            let line = row![file_icon(t, name, t.s(16.0)), words, stat('+', f.added, t.added()), stat('-', f.removed, t.removed())];
            col = col.push(press(t, line, Some(Msg::Diff(DiffMsg::Show(Scope::Uncommitted, Some(f.path.clone()))))));
        }
        if changes.len() > FILES {
            col = col.push(all_in_git(format!("{} more in Git", changes.len() - FILES)));
        }
        col = col.push(press(t, row![glyph(t, "list", quiet_ink), label(t, "Pull requests", 1.0)], Some(Msg::GoPulls)));
        if let Some(url) = facts.and_then(|f| f.web.as_ref()) {
            let words = format!("Open on {}", polaris_core::pulls::site_name(url));
            col = col.push(press(t, row![glyph(t, "external-link", quiet_ink), label(t, words, 1.0)], Some(Msg::LinkClicked(url.clone()))));
        }
        let commits = facts.map(|f| f.commits.as_slice()).unwrap_or_default();
        if !commits.is_empty() {
            col = col.push(sub(t, "Recent commits"));
        }
        for c in commits.iter().take(COMMITS) {
            let when = text(c.when.as_str()).size(t.s(11.0)).color(fade(quiet_ink, 0.7)).wrapping(uifont::Wrapping::None);
            let line = row![glyph(t, "git-commit-horizontal", quiet_ink), label(t, c.subject.as_str(), 1.0), when];
            col = col.push(press(t, line, Some(Msg::Diff(DiffMsg::Show(Scope::Commit { hash: c.hash.clone(), subject: c.subject.clone() }, None)))));
        }
        if commits.len() > COMMITS {
            col = col.push(all_in_git("More in Git".into()));
        }
        col
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_pull_request_needs_a_server() {
        let at = |remote: Option<&str>| Standing { remote: remote.map(Into::into), ..Standing::default() };
        assert!(offers_pull(None, Some(&at(Some("origin")))) && offers_pull(Some(false), Some(&at(Some("origin")))));
        assert!(!offers_pull(Some(true), Some(&at(Some("origin")))), "it is open already");
        assert!(!offers_pull(None, Some(&at(None))), "there is no server");
        assert!(offers_pull(None, None), "git has not told yet");
    }

    #[test]
    fn a_level_branch_says_nothing() {
        assert_eq!([sync_words(0, 0), sync_words(2, 0), sync_words(0, 1), sync_words(2, 1)], ["", "↑2", "↓1", "↑2 ↓1"]);
    }
}
