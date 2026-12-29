//! How the Diff tab looks (`DiffPanel.tsx`, `DiffPanelShell.tsx`, `DiffFileTree.tsx` in the Electron
//! app): a bar with what is on show and how, the files with their lines (`diff_view.rs`), and a tree
//! of them at the right. What it shows is `diff_tab.rs`'s business.

use crate::anim::{Show, To};
use crate::app::*;
use crate::chat::quiet;
use crate::diff_tab::{DiffMsg, Scope, Shown, Why, section_of};
use crate::diff_view::{color_of, diff_view};
use crate::fit::fit;
use crate::icons::{self, icon};
use crate::file_icons::file_icon;
use crate::theme::Tokens;
use crate::ui::{self, IconBtn, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::{Column, Row, column, container, row, space};
use iced::{Alignment, Color, Length, Padding};
use polaris_core::changed::{self, count};
use polaris_core::diff::Kind;
use polaris_core::model::*;
use polaris_core::review;

/// The field that finds a branch, to put the cursor in it when its list opens.
pub const BASE_SEARCH_ID: &str = "diff-base-search";
pub const SCOPE_W: f32 = 208.0;
pub const BASE_W: f32 = 288.0;
/// The tab is this wide at least before the bar also shows these.
const TOTALS_FROM: f32 = 420.0;
const BASE_FROM: f32 = 450.0;
const HEAD_FROM: f32 = 600.0;
/// Rows of the tree, branches in the list, and turns in the menu, at the most.
const TREE_ROWS: usize = 1000;
const REFS: usize = 200;
const TURNS: usize = 200;

/// The turns of a thread: the number of each, and when it began. The latest first.
pub(crate) fn turns(messages: &[Message]) -> Vec<(usize, u64)> {
    let begun = messages.iter().filter(|m| m.starts_turn()).enumerate();
    let mut out: Vec<(usize, u64)> = begun.filter_map(|(i, m)| m.began().map(|at| (i + 1, at))).collect();
    out.reverse();
    out
}

/// What the button that opens the menu says.
fn scope_name(scope: &Scope, messages: &[Message]) -> String {
    match scope {
        Scope::Changes => "Changes".into(),
        Scope::Uncommitted => "Uncommitted".into(),
        Scope::Commit { hash, .. } => format!("Commit {}", hash.get(..7).unwrap_or(hash)),
        Scope::Turn(sent) => {
            let turns = turns(messages);
            match turns.iter().position(|(_, at)| at == sent) {
                Some(0) => "Latest turn".into(),
                Some(i) => format!("Turn {}", turns[i].0),
                None => "Turn ?".into(),
            }
        }
    }
}

impl App {
    pub(crate) fn diff_page<'a>(&'a self, t: Tokens, p: &'a Project, thread: &'a Thread, fits: bool) -> El<'a> {
        let quiet_ink = fade(t.muted_foreground, 0.8);
        if p.remote.is_some() {
            return middle(t, "Changes are not read on other machines.".into(), quiet_ink, None, fits);
        }
        if !self.git.contains_key(&p.id) {
            return middle(t, "There are no changes to show because this project is not a git repository.".into(), quiet_ink, None, fits);
        }
        let scope = self.diff_scope(thread);
        let shown = self.diffs.shown.as_ref().filter(|s| s.want.thread == thread.id && s.want.scope == scope);
        let room = self.surface_room();
        let body = match shown {
            // Most lists are there before anybody could read this.
            None => middle(t, if self.diffs.slow() { "Loading changes…".into() } else { String::new() }, quiet_ink, None, fits),
            Some(s) => match &s.answer.files {
                Err(Why::NoRecord) => {
                    let instead = ui::btn("Show uncommitted changes").small().on(Msg::Diff(DiffMsg::Pick(Scope::Uncommitted))).el(t);
                    middle(t, "The folder was not recorded when this turn began, so there is nothing to compare it with.".into(), quiet_ink, Some(instead), fits)
                }
                Err(Why::Failed(why)) => middle(t, why.clone(), t.error_text, None, fits),
                Ok(files) if files.is_empty() => middle(t, "No net changes in this selection.".into(), quiet_ink, None, fits),
                Ok(_) => self.diff_list(t, s, thread, room, fits),
            },
        };
        column![crate::panel::subheader(t, self.diff_bar(t, thread, &scope, shown, room)), body].into()
    }

    fn diff_bar<'a>(&'a self, t: Tokens, thread: &'a Thread, scope: &Scope, shown: Option<&'a Shown>, room: f32) -> Row<'a, Msg> {
        let look = self.settings().diff;
        let on = |msg: DiffMsg| Msg::Diff(msg);
        let picker = |kind: PopupKind, button: El<'a>| crate::anim::probe(button, move |r| Msg::PillAt(kind, r));

        let name = ui::btn(scope_name(scope, &thread.messages)).small().trail("chevron-down").on(Msg::OpenPopup(PopupKind::DiffScope)).el(t);
        let mut left = row![picker(PopupKind::DiffScope, name)].spacing(8).align_y(Alignment::Center);
        if let (Scope::Changes, Some(answer)) = (scope, shown.map(|s| &s.answer).filter(|_| room >= t.s(BASE_FROM)))
            && let Some(base) = &answer.base
        {
            let (head, base) = (answer.branches.head.as_deref().unwrap_or("HEAD"), review::short(base));
            let mut line = row![].spacing(6).align_y(Alignment::Center);
            if room >= t.s(HEAD_FROM) {
                line = line.push(container(fit(head, t.s(12.0)).color(t.muted_foreground)).max_width((room * 0.18).min(t.s(192.0))));
            }
            line = line.push(icon("arrow-right", t.s(14.0), fade(t.muted_foreground, 0.7)));
            let button = ui::btn(base).small().ghost().trail("chevron-down").ink(t.muted_foreground).on(Msg::OpenPopup(PopupKind::DiffBase)).el(t);
            line = line.push(picker(PopupKind::DiffBase, ui::tip(t, button, format!("{head} → {base}"), None, Position::Bottom)));
            left = left.push(line);
        }

        let files = shown.map_or(0, |s| s.files().len());
        let button = |name: &str, active: bool, msg: DiffMsg, hint: &'static str| IconBtn::new(name).small().active(active).on(on(msg)).el(t, hint, None, Position::Bottom);
        let mut right = row![].spacing(2).align_y(Alignment::Center);
        if let Some(s) = shown.filter(|_| files > 0 && room >= t.s(TOTALS_FROM)) {
            let stat = |sign: char, n: usize, ink: Color| text(format!("{sign}{}", count(n))).size(t.s(11.0)).font(uifont::code_font()).color(ink).wrapping(Wrapping::None);
            right = right.push(row![stat('+', s.added, t.success), stat('-', s.removed, t.error)].spacing(4)).push(space().width(4));
        }
        if matches!(scope, Scope::Changes | Scope::Uncommitted) {
            right = right.push(if self.diffs.asked {
                container(icons::spinner("refresh-cw", t.s(14.0), t.muted_foreground, true)).center(t.s(24.0)).into()
            } else {
                button("refresh-cw", false, DiffMsg::Refresh, "Refresh diff")
            });
        }
        if files > 0 {
            let any = self.diffs.open.contains(&true);
            right = right.push(if any { button("chevrons-down-up", false, DiffMsg::All, "Collapse all files") } else { button("chevrons-up-down", false, DiffMsg::All, "Expand all files") });
        }
        right = right.push(ui::segments(
            t,
            [("Stacked diff view".into(), Some("rows-3"), !look.split, Some(on(DiffMsg::Split(false)))), ("Split diff view".into(), Some("columns-2"), look.split, Some(on(DiffMsg::Split(true))))],
        ));
        right = right.push(button("text-wrap", !look.straight, DiffMsg::Wrap, if look.straight { "Enable line wrapping" } else { "Disable line wrapping" }));
        right = right.push(button("pilcrow", !look.blanks, DiffMsg::Space, if look.blanks { "Hide whitespace changes" } else { "Show whitespace changes" }));
        if files > 0 {
            right = right.push(button("folder-tree", look.tree, DiffMsg::Tree, if look.tree { "Hide file tree" } else { "Show file tree" }));
        }
        row![container(left).width(Length::Fill).clip(true), right]
    }

    fn diff_list<'a>(&'a self, t: Tokens, shown: &'a Shown, thread: &'a Thread, room: f32, fits: bool) -> El<'a> {
        let (look, tab) = (self.settings().diff, &self.diffs);
        let list = key_of(&("diff", &shown.want.thread, &shown.want.scope));
        let files = shown.files();
        let notes = self.remark_notes(t, &section_of(&shown.want.scope, &thread.messages).0, files, &tab.open, |path| shown.place(path));
        let seen = tab.seen.as_ref().and_then(|seen| {
            let file = shown.place(&seen.path)?;
            let (at, to) = match seen.note {
                None => (file, To::Top),
                // A comment has a place as soon as the lines of its file are here.
                Some((line, to)) => (files.len() + notes.at(file, line).filter(|_| tab.open.get(file) == Some(&true))?, to),
            };
            Some(Show { n: seen.n, at, to, at_once: seen.at_once })
        });
        let view = diff_view(t, files, &tab.open, (list, tab.version), |act| Msg::Diff(DiffMsg::Act(act)));
        let view = view.split(look.split).wrap(!look.straight).reveals(true).notes(notes.notes).picked(notes.picked).remarks(notes.free);
        let thumb = Color { a: 0.5, ..t.muted_foreground };
        let list = crate::anim::smooth_scroll_show(view, list, thumb, seen, fits);
        if !look.tree {
            return list;
        }
        let width = (room * 0.4).clamp(160.0, 256.0);
        let line = container(space().width(1)).height(Length::Fill).style(move |_| surface(fade(t.border, 0.6), Color::TRANSPARENT, 0.0));
        let height = if fits { Length::Shrink } else { Length::Fill };
        row![container(list).width(Length::Fill), row![line, self.diff_tree(t, shown, fits)].width(width)].height(height).into()
    }

    /// The files in their folders. Every folder is open at first: the list is short, and it is the
    /// files that are looked for.
    fn diff_tree<'a>(&'a self, t: Tokens, shown: &'a Shown, fits: bool) -> El<'a> {
        let closed = &self.diffs.closed;
        let mut head = row![text("Files").size(t.s(12.0)).font(uifont::medium()).color(t.foreground), space::horizontal(), text(shown.files().len().to_string()).size(t.s(12.0)).color(t.muted_foreground)].spacing(6).align_y(Alignment::Center);
        if shown.tree.iter().any(|n| n.inside.is_some()) {
            let (glyph, hint) = if closed.is_empty() { ("chevrons-down-up", "Collapse all folders") } else { ("chevrons-up-down", "Expand all folders") };
            head = head.push(IconBtn::new(glyph).small().on(Msg::Diff(DiffMsg::Folders)).el(t, hint, None, Position::Bottom));
        }
        let head = container(head).center_y(t.s(28.0)).padding(Padding { left: 12.0, right: 8.0, ..Padding::ZERO });
        let rows = changed::rows(&shown.tree, &|path| !closed.contains(path));
        let mut list = Column::new();
        for r in rows.iter().take(TREE_ROWS) {
            let folder = r.node.inside.is_some();
            // Its name says what became of the file, its icon what it is.
            let (mark, ink) = if folder {
                (icon(if r.open { "chevron-down" } else { "chevron-right" }, t.s(14.0), t.muted_foreground), t.foreground)
            } else {
                let kind = shown.place(&r.node.path).map_or(Kind::Changed, |i| shown.files()[i].kind);
                (file_icon(t, &r.node.name, t.s(16.0)), color_of(kind, t.dark))
            };
            let mark = container(mark).center(t.s(16.0));
            let line = row![space().width(r.depth as f32 * 14.0), mark, space().width(5), fit(r.node.name.clone(), t.s(12.0)).color(ink).width(Length::Fill)].align_y(Alignment::Center);
            let msg = if folder { DiffMsg::Folder(r.node.path.clone()) } else { DiffMsg::File(r.node.path.clone()) };
            let on = !folder && self.diffs.picked.as_deref() == Some(r.node.path.as_str());
            let face = container(line).center_y(t.s(24.0)).padding([0, 6]).width(Length::Fill);
            list = list.push(quiet(face, Msg::Diff(msg), fade(t.foreground, 0.07), 5.0).selected(on, fade(t.foreground, 0.12), None));
        }
        if rows.len() > TREE_ROWS {
            list = list.push(container(text(format!("{} more", rows.len() - TREE_ROWS)).size(t.s(12.0)).color(t.muted_foreground)).padding([4, 12]));
        }
        let list = container(list).padding(Padding { top: 4.0, right: 8.0, bottom: 8.0, left: 8.0 }).width(Length::Fill);
        column![head, crate::panel::scrolled(t, list, key_of(&("diff-tree", &shown.want.thread, &shown.want.scope)), fits)].width(Length::Fill).into()
    }

    /// Which changes to show.
    pub(crate) fn diff_scope_popup<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let now = self.diff_scope(thread);
        let pick = |label: String, scope: Scope| ui::item(label).selected(scope == now).on(Msg::Diff(DiffMsg::Pick(scope)));
        let turns = turns(&thread.messages);
        let mut list = column![pick("Changes".into(), Scope::Changes).el(t), pick("Uncommitted".into(), Scope::Uncommitted).el(t)];
        if let Some((_, sent)) = turns.first() {
            list = list.push(pick("Latest turn".into(), Scope::Turn(*sent)).el(t));
        }
        if let Scope::Commit { hash, subject } = &now {
            let label = if subject.is_empty() { hash.clone() } else { subject.clone() };
            list = list.push(ui::item(label).selected(true).on(Msg::ClosePopup).el(t));
        }
        if turns.len() < 2 {
            return list.into();
        }
        list = list.push(ui::menu_rule(t)).push(ui::menu_label(t, "Turns"));
        for (n, sent) in turns.into_iter().take(TURNS) {
            list = list.push(pick(format!("Turn {n}"), Scope::Turn(sent)).hint(t, ago(sent)).el(t));
        }
        container(smooth_fit(t, list, key_of(&("diff-scope", &thread.id)))).max_height(t.s(320.0)).into()
    }

    /// The branches to compare with, and a field to find one (`DiffBaseRefPicker`).
    pub(crate) fn diff_base_popup<'a>(&'a self, t: Tokens) -> El<'a> {
        let Some(shown) = &self.diffs.shown else { return space().into() };
        let (branches, query) = (&shown.answer.branches, self.diffs.query.trim().to_lowercase());
        // Compared with itself, it never changed.
        let own = branches.head.as_ref().map(|head| format!("refs/heads/{head}"));
        let found: Vec<&String> = branches.all.iter().filter(|b| own.as_ref() != Some(b) && review::short(b).to_lowercase().contains(&query)).take(REFS).collect();
        let pick = |base: Option<&String>| Msg::Diff(DiffMsg::Base(base.cloned()));
        let first = found.first().copied().filter(|_| !query.is_empty()).cloned();
        let field = crate::fields::input("Search refs…", &self.diffs.query, |q| Msg::Diff(DiffMsg::Query(q)), |i| {
            let i = i.id(BASE_SEARCH_ID).font(uifont::current()).size(t.s(14.0)).padding(0).style(move |_, s| ui::bare_style(t, s));
            if let Some(first) = first { i.on_submit(Msg::Diff(DiffMsg::Base(Some(first)))) } else { i }
        });
        let search = container(row![icon("search", t.s(16.0), fade(t.muted_foreground, 0.55)), field].spacing(6).align_y(Alignment::Center)).center_y(t.s(32.0)).padding([0, 8]);
        let mut list = Column::new();
        if query.is_empty() {
            let mut item = ui::item("Automatic").selected(self.diff_base().is_none()).on(pick(None));
            if let Some(base) = &branches.base {
                item = item.hint(t, ellipsize(review::short(base), 24));
            }
            list = list.push(item.el(t));
        }
        if found.is_empty() {
            list = list.push(container(text("No matching refs.").size(t.s(12.0)).color(t.muted_foreground)).padding([8, 8]));
        }
        for name in found {
            let remote = name.starts_with("refs/remotes/");
            let on = self.diff_base() == Some(name);
            list = list.push(ui::item(review::short(name)).icon(if remote { "globe" } else { "git-branch" }).selected(on).on(pick(Some(name))).el(t));
        }
        column![search, ui::menu_rule(t), container(smooth_fit(t, list, key_of(&"diff-base"))).max_height(t.s(256.0))].into()
    }
}

/// Words in place of a list.
fn middle<'a>(t: Tokens, words: String, ink: Color, more: Option<El<'a>>, fits: bool) -> El<'a> {
    let words = text(words).size(t.s(12.0)).line_height(1.5).color(ink).align_x(Alignment::Center).wrapping(Wrapping::WordOrGlyph);
    let words = column![words].push(more).spacing(12).align_x(Alignment::Center).max_width(t.s(340.0));
    let body = container(words).center_x(Length::Fill).padding([24, 20]);
    if fits { body.into() } else { body.center_y(Length::Fill).into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_are_numbered_by_their_prompts() {
        let prompt = |at: Option<u64>, steer: bool| Message::User { text: "go".into(), attachments: vec![], at, steer };
        let talk = [prompt(None, false), prompt(Some(20), false), prompt(Some(25), true), prompt(Some(30), false)];
        assert_eq!(turns(&talk), [(3, 30), (2, 20)]);
        let name = |scope: Scope| scope_name(&scope, &talk);
        assert_eq!([name(Scope::Turn(30)), name(Scope::Turn(20)), name(Scope::Turn(25))], ["Latest turn", "Turn 2", "Turn ?"]);
        assert_eq!(name(Scope::Commit { hash: "0123456789abcdef".into(), subject: "Fix it".into() }), "Commit 0123456");
        assert_eq!(name(Scope::Commit { hash: "0123".into(), subject: String::new() }), "Commit 0123");
        // One that the agent began itself counts, too.
        let woke = polaris_core::background::notice(&talk, &[], 40);
        assert_eq!(turns(&[&talk[..], &[woke]].concat()), [(4, 40), (3, 30), (2, 20)]);
    }
}
