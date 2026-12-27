//! The thread details card (`ThreadDetailsCard.tsx`): it floats at the chat's top right with the
//! project and its folder, the branch, and what changed.

use crate::app::*;
use crate::fit::fit;
use crate::icons::icon;
use crate::panel::PanelMsg;
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, text};
use crate::view::*;
use iced::widget::{Column, Row, button, column, container, row, space};
use iced::{Alignment, Background, Border, Color, Length, Padding};
use polaris_core::model::*;
use std::borrow::Cow;

/// Every row of the card is this high.
const ROW: f32 = 32.0;
/// The space round a section's rows.
const SECTION: Padding = Padding { top: 8.0, right: 8.0, bottom: 10.0, left: 8.0 };

fn glyph<'a>(t: Tokens, name: &str, ink: Color) -> El<'a> {
    container(icon(name, t.s(16.0), ink)).center_x(t.s(16.0)).into()
}

fn label<'a>(t: Tokens, words: impl Into<Cow<'a, str>>, k: f32) -> El<'a> {
    fit(words, t.s(13.0)).font(uifont::medium()).color(fade(t.foreground, 0.8 * k)).width(Length::Fill).into()
}

/// A row's content at the card's measures: 32 px high, 10 px at its sides and between its parts.
fn face<'a>(t: Tokens, parts: Row<'a, Msg>) -> iced::widget::Container<'a, Msg> {
    container(parts.spacing(10).align_y(Alignment::Center)).center_y(t.s(ROW)).padding([0, 10]).width(Length::Fill)
}

/// A row that does something: it lights up under the pointer.
fn press<'a>(t: Tokens, parts: Row<'a, Msg>, msg: Option<Msg>) -> El<'a> {
    let lit = if msg.is_some() { t.accent } else { Color::TRANSPARENT };
    crate::anim::hover(button(face(t, parts)).padding(0).width(Length::Fill).on_press_maybe(msg).style(|_, _| button::Style::default()), lit, 10.0).into()
}

/// The narrow second button at a row's end, after a hairline.
fn more<'a>(t: Tokens, name: &str, hint: &'a str, msg: impl Into<Option<Msg>>) -> El<'a> {
    let rule = container(space().width(1).height(16)).style(move |_| surface(fade(t.foreground, 0.04), Color::TRANSPARENT, 0.0));
    let b = crate::anim::hover(button(container(icon(name, t.s(16.0), t.muted_foreground)).center(t.s(ROW))).padding(0).on_press_maybe(msg.into()).style(|_, _| button::Style::default()), t.accent, 10.0);
    row![rule, ui::tip(t, b, hint, None, Position::Bottom)].align_y(Alignment::Center).into()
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
            None => row![
                press(t, row![glyph(t, "folder-open", fade(t.foreground, 0.9)), label(t, format!("Open in {}", polaris_core::platform::file_manager(std::env::consts::OS)), 1.0)], Some(Msg::OpenFolder(p.id.clone()))),
                more(t, "chevron-down", "Project actions", Msg::OpenMenu(p.id.clone())),
            ]
            .align_y(Alignment::Center)
            .into(),
        });
        let mut all = column![container(workspace).padding(SECTION)];

        // Version control: the branch, a pull request, the uncommitted changes.
        if p.remote.is_none()
            && let Some(g) = self.git.get(&p.id)
        {
            let facts = self.panel.git.get(&p.id);
            let branch = g.branch.clone().unwrap_or_else(|| "detached".into());
            let shown = if self.panel.switching { "Switching…".to_owned() } else { branch.clone() };
            let mut head = row![glyph(t, "git-branch", fade(t.muted_foreground, 0.7)), label(t, shown, 1.0)];
            let sync = facts.and_then(|f| f.ahead_behind).map(|(a, b)| sync_words(a, b)).unwrap_or_default();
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
                    let line = row![
                        container(icon("check", t.s(12.0), if current { t.primary_text } else { Color::TRANSPARENT })).center_x(t.s(16.0)),
                        fit(b.as_str(), t.s(12.0)).font(uifont::code_font()).color(fade(t.foreground, 0.8)).width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center);
                    let msg = (!current).then(|| Msg::Panel(PanelMsg::Switch(p.id.clone(), b.clone())));
                    let lit = if current { Color::TRANSPARENT } else { t.accent };
                    list = list.push(crate::anim::hover(
                        button(container(line).center_y(t.s(28.0)).padding([0, 10]).width(Length::Fill)).padding(0).width(Length::Fill).on_press_maybe(msg).style(|_, _| button::Style::default()),
                        lit,
                        8.0,
                    ));
                }
                git = git.push(container(iced::widget::scrollable(list).height(Length::Shrink)).max_height(t.s(172.0)));
            }
            git = git.push(press(
                t,
                row![glyph(t, "git-pull-request", t.muted_foreground), label(t, "Create pull request", 1.0)],
                Some(Msg::NewPull(crate::new_pull::NewPullMsg::Open(Some(p.id.clone())))),
            ));
            let k = if g.files == 0 { 0.64 } else { 1.0 };
            let stat = |sign: char, n: String, ink: Color| text(format!("{sign}{n}")).size(t.s(11.0)).font(uifont::code_font()).color(fade(ink, k));
            git = git.push(press(
                t,
                row![glyph(t, "file-diff", fade(t.muted_foreground, k)), label(t, "Changes", k), row![stat('+', g.added.to_string(), t.success), stat('-', g.removed.to_string(), t.error)].spacing(4)],
                (g.files > 0).then(|| Msg::Panel(PanelMsg::ShowChanges(p.id.clone()))),
            ));
            all = all.push(ui::rule_of(hair)).push(container(git).padding(SECTION));
        }

        let bg = fade(t.card, 0.84);
        let card = container(all).padding(1).width(crate::chat::DETAILS).style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border { color: crate::theme::edge(bg, fade(t.foreground, 0.1)), width: 1.0, radius: 22.0.into() },
            ..Default::default()
        });
        solid(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_branch_says_nothing() {
        assert_eq!([sync_words(0, 0), sync_words(2, 0), sync_words(0, 1), sync_words(2, 1)], ["", "↑2", "↓1", "↑2 ↓1"]);
    }
}
