//! What git says of the project: the branch, the changes and the latest commits.

use super::*;
use iced::widget::column;

/// Commits read under the branch, and shown before "Show all".
pub(super) const COMMITS: usize = 25;

pub(super) const COMMITS_SHOWN: usize = 8;

/// What git says about a project, read in the background.
#[derive(Debug, Clone, Default)]
pub struct GitFacts {
    /// The folder it is about: the project's, or a worktree of it.
    pub dir: PathBuf,
    /// It is in a repository.
    pub repo: bool,
    /// How its branch stands with the remote.
    pub standing: polaris_core::ship::Standing,
    pub branches: Vec<String>,
    pub commits: Vec<Commit>,
    /// Each uncommitted file.
    pub changes: Vec<FileChange>,
    /// The repository's page on GitHub or a Forgejo server.
    pub web: Option<String>,
    /// The repositories in a folder that is none itself, by their paths from it.
    pub inside: Vec<String>,
}

/// What git knows about a folder. Blocking: each part of it starts git, some more than once.
/// `search`: a folder that is no repository may be searched for some.
pub(super) fn read_facts(dir: PathBuf, search: bool) -> GitFacts {
    use polaris_core::{git, pulls, ship};
    if !dir.ancestors().any(|d| d.join(".git").exists()) {
        let found = if search { pulls::repos_in(&dir) } else { vec![] };
        return GitFacts { inside: found.iter().map(|d| crate::new_pull::repo_label(&dir, d)).collect(), dir, ..Default::default() };
    }
    let facts = std::thread::scope(|s| {
        let (branches, commits, changes, web) = (s.spawn(|| git::branches(&dir)), s.spawn(|| git::commits(&dir, COMMITS)), s.spawn(|| git::changes(&dir)), s.spawn(|| pulls::web_page(&dir)));
        GitFacts {
            repo: true,
            standing: ship::standing(&dir),
            branches: branches.join().unwrap_or_default(),
            commits: commits.join().unwrap_or_default(),
            changes: changes.join().unwrap_or_default(),
            web: web.join().unwrap_or_default(),
            ..Default::default()
        }
    });
    GitFacts { dir, ..facts }
}

impl App {
    /// Git: the branch (a click lists the others) and refresh in the bar, then each uncommitted
    /// file and the recent commits. A click on any of them shows its diff.
    pub(super) fn git_view<'a>(&'a self, t: Tokens, p: &'a Project, fits: bool) -> El<'a> {
        if p.remote.is_some() {
            return note(t, "Git is not read on other machines.");
        }
        let Some(g) = self.git.get(&p.id) else { return note(t, "Not a git repository.") };
        let facts = self.panel.git.get(&p.id);
        let branch = g.branch.clone().unwrap_or_else(|| "detached".into());
        let label = if self.panel.switching { "Switching…".to_owned() } else { branch.clone() };
        let mut branch_row = row![icon("git-branch", t.s(14.0), t.muted_foreground), fit(label, t.s(13.0)).font(uifont::medium()).color(fade(t.foreground, 0.8)).width(Length::Fill)].spacing(8).align_y(Alignment::Center);
        if let Some(s) = facts.map(|f| &f.standing).filter(|s| s.copy.is_some() || s.ahead > 0) {
            let sync = crate::details::sync_words(s.ahead, s.behind);
            branch_row = branch_row.push(text(if sync.is_empty() { "in sync".to_owned() } else { sync }).size(t.s(12.0)).color(fade(t.muted_foreground, 0.7)).wrapping(Wrapping::None));
        }
        branch_row = branch_row.push(icon(if self.panel.picking { "chevron-up" } else { "chevron-down" }, t.s(14.0), t.muted_foreground));
        let branch_btn = quiet(container(branch_row).center_y(t.s(28.0)).padding([0, 9]).width(Length::Fill), (!self.panel.switching).then_some(Msg::Panel(PanelMsg::PickBranch)), t.accent, 8.0).selected(self.panel.picking, t.accent, None);
        let tools = row![IconBtn::new("refresh-cw").small().on(Msg::Panel(PanelMsg::Refresh(p.id.clone()))).el(t, "Refresh", None, Position::Bottom), container(branch_btn).width(Length::Fill)];

        let mut col = Column::new().spacing(2);
        if self.panel.picking {
            let mut list = Column::new().spacing(1);
            let branches = facts.map(|f| f.branches.as_slice()).unwrap_or_default();
            if branches.is_empty() {
                list = list.push(note(t, "No local branches."));
            }
            for b in branches {
                let current = *b == branch;
                let face = row![
                    container(icon("check", t.s(14.0), if current { t.primary_text } else { Color::TRANSPARENT })).center(t.s(16.0)),
                    fit(b.as_str(), t.s(13.0)).color(t.foreground).width(Length::Fill),
                ]
                .spacing(8)
                .align_y(Alignment::Center);
                list = list.push(quiet(container(face).center_y(t.s(28.0)).padding([0, 8]).width(Length::Fill), (!current).then(|| Msg::Panel(PanelMsg::Switch(p.id.clone(), b.clone()))), t.accent, 6.0).selected(current, fade(t.foreground, 0.08), None));
            }
            col = col.push(container(list).padding(ui::MENU_PAD).width(Length::Fill).style(ui::popover(t, ui::MENU_RADIUS)));
            col = col.push(space().height(4));
        }

        // Uncommitted changes: the total (a click shows the whole diff), then each file.
        let stat = |sign: char, n: usize, ink: Color| text(format!("{sign}{n}")).size(t.s(11.0)).font(uifont::code_font()).color(ink).wrapping(Wrapping::None);
        let total = row![
            text(if g.files == 0 { "No uncommitted changes".to_owned() } else { format!("{} changed file{}", g.files, if g.files == 1 { "" } else { "s" }) }).size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground).width(Length::Fill),
            stat('+', g.added, t.added()),
            stat('-', g.removed, t.removed()),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        col = col.push(quiet(container(total).center_y(t.s(28.0)).padding([0, 8]).width(Length::Fill), (g.files > 0).then(|| Msg::Diff(DiffMsg::Show(Scope::Uncommitted, None))), fade(t.accent, 0.6), 8.0));
        let files = facts.map(|f| f.changes.as_slice()).unwrap_or_default();
        for f in files.iter().take(CHANGED_SHOWN) {
            let (name, dir) = split_path(&f.path);
            let mut names = row![fit(name.to_owned(), t.s(12.0)).color(t.foreground)].spacing(6).align_y(Alignment::Center).width(Length::Fill);
            if !dir.is_empty() {
                names = names.push(fit(dir.to_owned(), t.s(11.0)).color(fade(t.muted_foreground, 0.7)).width(Length::Fill));
            }
            let item = row![file_icon(t, name, t.s(16.0)), names, stat('+', f.added, t.added()), stat('-', f.removed, t.removed())].spacing(6).align_y(Alignment::Center);
            col = col.push(quiet(container(item).center_y(t.s(TREE_ROW)).padding([0, 8]).width(Length::Fill), Msg::Diff(DiffMsg::Show(Scope::Uncommitted, Some(f.path.clone()))), fade(t.foreground, 0.07), 5.0));
        }
        if files.len() > CHANGED_SHOWN {
            col = col.push(note(t, &format!("{} more in the full diff.", files.len() - CHANGED_SHOWN)));
        }

        col = col.push(sub(t, "Recent commits"));
        let commits = facts.map(|f| f.commits.as_slice()).unwrap_or_default();
        if commits.is_empty() {
            col = col.push(note(t, "No commits yet."));
        }
        let shown = if self.panel.all_commits { commits.len() } else { COMMITS_SHOWN };
        for c in commits.iter().take(shown) {
            let item = row![
                container(icon("git-commit-horizontal", t.s(14.0), t.muted_foreground)).center(t.s(16.0)),
                column![
                    text(c.subject.as_str()).size(t.s(13.0)).color(fade(t.foreground, 0.8)).wrapping(Wrapping::WordOrGlyph),
                    row![
                        text(c.hash.as_str()).size(t.s(11.0)).font(uifont::code_font()).color(t.primary_text),
                        text(format!("{} · {}", c.author, c.when)).size(t.s(12.0)).color(fade(t.muted_foreground, 0.7)).wrapping(Wrapping::WordOrGlyph),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                ]
                .spacing(2)
                .width(Length::Fill),
            ]
            .spacing(8);
            col = col.push(quiet(container(item).padding([6, 8]).width(Length::Fill), Msg::Diff(DiffMsg::Show(Scope::Commit { hash: c.hash.clone(), subject: c.subject.clone() }, None)), fade(t.accent, 0.6), 8.0));
        }
        if commits.len() > COMMITS_SHOWN {
            let label = if self.panel.all_commits { "Show fewer".to_owned() } else { format!("Show all {}", commits.len()) };
            col = col.push(container(ui::btn(label).ghost().small().on(Msg::Panel(PanelMsg::MoreCommits)).el(t)).padding([4, 0]));
        }
        let body = container(col).padding(Padding { top: 4.0, right: 8.0, bottom: 8.0, left: 8.0 }).width(Length::Fill);
        column![subheader(t, tools), scrolled(t, body, key_of(&("panel", "git", &p.id)), fits)].into()
    }
}
