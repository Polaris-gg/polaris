//! The project's files as a tree, and those found by name.

use super::*;
use iced::widget::column;

/// Changed files listed under Git.
pub(super) const CHANGED_SHOWN: usize = 40;

/// Entries shown per folder, and rows in the whole tree.
pub(super) const PER_DIR: usize = 300;

pub(super) const TREE_ROWS: usize = 800;

/// File search: results kept, and entries walked at most.
pub(super) const FOUND: usize = 200;

pub(super) const SEARCH_BUDGET: usize = 60_000;

/// The file tree (`@pierre/trees` at its compact density): a row's height, the room on each
/// side of the rows, and how far a level steps in.
pub(super) const TREE_ROW: f32 = 24.0;

pub(super) const TREE_SIDE: f32 = 18.0;

pub(super) const TREE_STEP: f32 = 19.0;

/// Every folder from `root` down to `dir` (both included), for opening the tree to it.
pub(super) fn chain(root: &std::path::Path, dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = dir.ancestors().take_while(|a| a.starts_with(root) && *a != root).map(|a| a.to_path_buf()).collect();
    out.reverse();
    out
}

/// The rows of the file tree while they are made.
#[derive(Default)]
pub(super) struct TreeRows<'a> {
    pub(super) rows: Vec<El<'a>>,
    /// The file in view.
    pub(super) on: Option<&'a Path>,
    /// The place of the row that was looked for ([`Panel::seek`]).
    pub(super) sought: Option<usize>,
}

impl App {
    /// Opens the tree of the project's files down to one of them and brings it into sight.
    pub(crate) fn show_in_tree(&mut self, path: &Path) -> Task<Msg> {
        let Some(root) = self.active_thread.as_deref().and_then(|id| self.thread(id)).and_then(|t| self.project(&t.project_id)).map(|p| self.checkout_path(p).clone()) else {
            return Task::none();
        };
        self.panel.filter.clear();
        self.panel.found = Some(vec![]);
        let dirs = chain(&root, if path.is_dir() { path } else { path.parent().unwrap_or(path) });
        self.panel.open_dirs.extend(dirs.iter().cloned());
        let n = self.panel.seek.as_ref().map_or(0, |(n, _)| *n) + 1;
        self.panel.seek = Some((n, path.to_owned()));
        Task::batch(dirs.into_iter().map(list_task))
    }

    /// The project's files (`FileBrowserPanel.tsx`): refresh, a search and folding in the bar,
    /// then the tree, or what the search found.
    pub(crate) fn files_view<'a>(&'a self, t: Tokens, p: &'a Project, fits: bool) -> El<'a> {
        if p.remote.is_some() {
            return note(t, "The folder is on another machine.");
        }
        let id = p.id.clone();
        let search = crate::fields::input("Search files", &self.panel.filter, move |q| Msg::Panel(PanelMsg::Filter(id.clone(), q)), |i| {
            i.font(uifont::current()).size(t.s(14.0)).padding([5, 9]).style(move |_, status| iced::widget::text_input::Style {
                background: Background::Color(match status {
                    iced::widget::text_input::Status::Hovered => fade(t.muted, 0.4),
                    _ => Color::TRANSPARENT,
                }),
                border: Border { color: if matches!(status, iced::widget::text_input::Status::Focused { .. }) { t.input } else { Color::TRANSPARENT }, width: 1.0, radius: 8.0.into() },
                icon: t.muted_foreground,
                placeholder: fade(t.muted_foreground, 0.72),
                value: t.foreground,
                selection: t.primary_subtle,
            })
        });
        let mut tools = row![IconBtn::new("refresh-cw").small().on(Msg::Panel(PanelMsg::Refresh(p.id.clone()))).el(t, "Refresh files", None, Position::Bottom), container(search).width(Length::Fill)];
        if !self.panel.open_dirs.is_empty() && self.panel.filter.is_empty() {
            tools = tools.push(IconBtn::new("chevrons-down-up").small().on(Msg::Panel(PanelMsg::CollapseDirs)).el(t, "Collapse all folders", None, Position::Bottom));
        }
        let body: El<'a> = if !self.panel.filter.trim().is_empty() {
            scrolled(t, self.found_view(t, p), key_of(&("panel", "found", &p.id)), fits)
        } else if !self.panel.listings.contains_key(self.checkout_path(p)) {
            note(t, "Loading files…")
        } else {
            let mut tree = TreeRows { on: self.file_in_view().map(|file| file.path.as_path()), ..TreeRows::default() };
            self.tree_rows(t, self.checkout_path(p), 0, &mut tree);
            if tree.rows.is_empty() {
                note(t, "The folder is empty.")
            } else {
                let show = self.panel.seek.as_ref().and_then(|(n, _)| Some(Show { n: *n, at: tree.sought?, within: None, to: To::Middle, at_once: true }));
                let rows = Column::with_children(tree.rows).padding(Padding { left: TREE_SIDE, right: TREE_SIDE, bottom: 8.0, top: 0.0 }).width(Length::Fill);
                let list = crate::anim::smooth_scroll_show(rows, key_of(&("panel", "files", &p.id)), Color { a: 0.5, ..t.muted_foreground }, show, fits);
                mouse_area(list).on_enter(Msg::Panel(PanelMsg::TreeHover(true))).on_exit(Msg::Panel(PanelMsg::TreeHover(false))).into()
            }
        };
        column![subheader(t, tools), body].into()
    }

    /// Search results: name, then the folder it is in. A file opens; a folder opens in the tree.
    pub(super) fn found_view<'a>(&'a self, t: Tokens, p: &'a Project) -> El<'a> {
        let Some(found) = &self.panel.found else { return note(t, "Loading files…") };
        if found.is_empty() {
            return note(t, "No file or folder by that name.");
        }
        let mut col = Column::new().spacing(0);
        for rel in found {
            let path = self.checkout_path(p).join(rel);
            let is_dir = path.is_dir();
            let (name, dir) = split_path(rel);
            let on = self.file_in_view().is_some_and(|file| file.path == path);
            let msg = if is_dir { PanelMsg::Reveal(path.clone()) } else { PanelMsg::OpenFile(path.clone()) };
            let item = row![
                container(if is_dir { icon("folder", t.s(14.0), t.muted_foreground) } else { file_icon(t, name, t.s(16.0)) }).center(t.s(16.0)),
                column![
                    fit(name.to_owned(), t.s(12.0)).color(t.foreground).width(Length::Fill),
                    fit(if dir.is_empty() { "top folder".to_owned() } else { dir.to_owned() }, t.s(11.0)).color(fade(t.muted_foreground, 0.7)).width(Length::Fill),
                ]
                .spacing(1)
                .width(Length::Fill),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            let row = quiet(container(item).padding([3, 6]).width(Length::Fill), Msg::Panel(msg), fade(t.foreground, 0.07), 5.0).selected(on, fade(t.foreground, 0.12), None);
            col = col.push(mouse_area(row).on_right_press(Msg::File(FileMsg::Menu(path, Origin::Tree))));
        }
        let mut all = column![container(col).padding(Padding { left: TREE_SIDE, right: TREE_SIDE, bottom: 4.0, top: 0.0 })];
        if found.len() >= FOUND {
            all = all.push(note(t, "More matches available. Refine your search."));
        }
        all.into()
    }

    /// The tree's rows: a folder is a chevron and its name, a file an icon and its name. Under
    /// the pointer the tree shows a guide down each open folder.
    pub(super) fn tree_rows<'a>(&'a self, t: Tokens, dir: &PathBuf, depth: usize, tree: &mut TreeRows<'a>) {
        let Some(entries) = self.panel.listings.get(dir) else { return };
        let guide = if self.panel.tree_hover { fade(t.muted_foreground, 0.19) } else { Color::TRANSPARENT };
        let stepped = |depth: usize| -> Row<'a, Msg> {
            let mut line = Row::new().align_y(Alignment::Center).height(t.s(TREE_ROW));
            for _ in 0..depth {
                // A level's guide runs under the middle of its folder's chevron.
                let rule = container(space().width(1)).height(Length::Fill).style(move |_| surface(guide, Color::TRANSPARENT, 0.0));
                line = line.push(container(rule).width(TREE_STEP).height(Length::Fill).padding(Padding { left: 7.0, ..Padding::ZERO }));
            }
            line
        };
        let aside = |depth: usize, words: String| -> El<'a> { stepped(depth).push(space().width(27)).push(text(words).size(t.s(12.0)).color(t.muted_foreground)).into() };
        for e in entries.iter().take(PER_DIR) {
            if tree.rows.len() >= TREE_ROWS {
                return;
            }
            if self.panel.seek.as_ref().is_some_and(|(_, path)| *path == e.path) {
                tree.sought = Some(tree.rows.len());
            }
            let open = e.is_dir && self.panel.open_dirs.contains(&e.path);
            let (mark, msg) = if e.is_dir {
                (icon(if open { "chevron-down" } else { "chevron-right" }, t.s(14.0), t.muted_foreground), PanelMsg::Dir(e.path.clone()))
            } else {
                (file_icon(t, &e.name, t.s(16.0)), PanelMsg::OpenFile(e.path.clone()))
            };
            let line = stepped(depth)
                .push(container(mark).center(t.s(16.0)))
                .push(space().width(5))
                .push(fit(e.name.as_str(), t.s(12.0)).color(t.foreground).width(Length::Fill));
            let on = tree.on == Some(e.path.as_path());
            let row = quiet(container(line).padding([0, 6]).width(Length::Fill), Msg::Panel(msg), fade(t.foreground, 0.07), 5.0).selected(on, fade(t.foreground, 0.12), None);
            tree.rows.push(mouse_area(row).on_right_press(Msg::File(FileMsg::Menu(e.path.clone(), Origin::Tree))).into());
            if open {
                if self.panel.listings.contains_key(&e.path) {
                    self.tree_rows(t, &e.path, depth + 1, tree);
                } else {
                    tree.rows.push(aside(depth + 1, "…".to_owned()));
                }
            }
        }
        if entries.len() > PER_DIR {
            tree.rows.push(aside(depth, format!("{} more not shown", entries.len() - PER_DIR)));
        }
    }
}
