//! The composer's pickers: model (search, rail, favorites), reasoning level, access and usage, and
//! a new thread's project picker. Their measures are the Electron app's (`ModelPickerContent.tsx`,
//! `ModelListRow.tsx`, `TraitsPicker.tsx`, `ui/menu.tsx`).

use crate::app::*;
use crate::file_crumbs::CrumbMsg;
use crate::file_tab::FilesMsg;
use crate::fit::fit;
use crate::icons::icon;
use crate::keys;
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, text};
use crate::view::*;
use iced::widget::{Column, button, column, container, mouse_area, row, space, stack};
use iced::{Alignment, Background, Border, Color, Length, Padding};
use polaris_core::catalog::{self, Access};
use polaris_core::model::*;

/// The text field of the model picker, to put the cursor in it when the picker opens.
pub const MODEL_SEARCH_ID: &str = "model-search";
/// The field of a model's menu, where its nickname is typed.
pub const NICKNAME_ID: &str = "model-nickname";
/// The model picker: 360 px wide inside its edge, a 43 px search row over a list of 303 px.
const MODEL_W: f32 = 362.0;
const MODEL_SEARCH_H: f32 = 43.0;
const MODEL_LIST_H: f32 = 303.0;
/// The agents beside the picker's list, from the top.
const RAILS: [ProviderKind; 8] = {
    use ProviderKind::*;
    [OpenCode, Codex, Claude, Antigravity, Cursor, Grok, Pi, Acp]
};
/// Between a pop-up and the button that opened it.
const GAP: f32 = 6.0;

pub fn provider_mark<'a>(t: Tokens, p: ProviderKind) -> El<'a> {
    crate::icons::provider_logo(crate::pages::logo_id(p), t.s(15.0), t)
}

/// A model's logo: its maker's for OpenCode models (Gemini, DeepSeek, ...), else the agent's.
pub fn model_mark<'a>(t: Tokens, p: ProviderKind, model: Option<&str>) -> El<'a> {
    model_mark_at(t, p, model, 15.0)
}

pub fn model_mark_at<'a>(t: Tokens, p: ProviderKind, model: Option<&str>, size: f32) -> El<'a> {
    if p == ProviderKind::OpenCode
        && let Some(el) = model.and_then(catalog::model_logo).and_then(|l| crate::icons::model_logo(l, t.s(size), t))
    {
        return el;
    }
    crate::icons::provider_logo(crate::pages::logo_id(p), t.s(size), t)
}

pub fn access_icon_name(a: Access) -> &'static str {
    match a {
        Access::Supervised => "lock",
        Access::AutoEdits => "pencil",
        Access::Auto => "sparkles",
        Access::Full => "lock-open",
    }
}

/// A row of a composer menu: 6 by 10 px inside, its corners concentric with the menu's. The chosen one stays lit, and the
/// arrow keys reach it.
pub fn menu_row<'a>(t: Tokens, content: impl Into<El<'a>>, chosen: bool, msg: Msg) -> El<'a> {
    let face = button(container(content).padding([6, 10]).width(Length::Fill)).padding(0).width(Length::Fill).on_press(msg.clone()).style(move |_, _| button::Style { text_color: t.foreground, ..Default::default() });
    crate::anim::hover(face, t.accent, ui::ROW_RADIUS).selected(chosen, fade(t.foreground, 0.08), None).runs(msg).into()
}

/// The name of a composer menu, over its rows.
pub const HEAD_H: f32 = 30.0;

pub fn menu_head<'a>(t: Tokens, name: &'a str) -> El<'a> {
    text(name).size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground).width(Length::Fill).into()
}

/// The check at the end of the chosen row; the others keep its place.
pub fn check<'a>(t: Tokens, chosen: bool) -> El<'a> {
    let glyph: El<'a> = if chosen { icon("check", t.s(14.0), t.primary_text).into() } else { space().into() };
    container(glyph).center(t.s(16.0)).into()
}

/// Whether a pop-up grows in as the Electron app's popovers do (`ui/popover.tsx`). The others
/// are its menus, selects and comboboxes, which have no transition.
fn grows(kind: PopupKind) -> bool {
    matches!(kind, PopupKind::Model | PopupKind::Usage | PopupKind::Context)
}

/// Whether the thread goes on with this model.
pub(crate) fn in_use(thread: &Thread, m: &catalog::ModelInfo) -> bool {
    thread.model.as_deref() == Some(m.id) || (thread.model.is_none() && m.provider == thread.provider && (catalog::default_model(thread.provider).id == m.id || catalog::codex_default_id() == Some(m.id)))
}

impl App {
    pub fn popup_overlay<'a>(&'a self, t: Tokens, popup: &'a Popup) -> El<'a> {
        if popup.kind == PopupKind::Tools {
            // Under the tool's name in the title bar, their left edges in line.
            let r = self.pill_at.get(&popup.kind).copied().unwrap_or_default();
            let menu = self.tools_popup(t);
            return stack![ui::around(Msg::ClosePopup), container(menu).padding(Padding { top: r.y + r.height + 4.0, left: r.x.max(8.0), ..Padding::ZERO })].into();
        }
        if popup.kind == PopupKind::Combined {
            // Under its button at the right of the title bar, their right edges in line.
            let (r, w) = (self.pill_at.get(&popup.kind).copied().unwrap_or_default(), t.s(crate::diff_page::combined::PROJECTS_W));
            let left = (r.x + r.width - w).max(8.0);
            return stack![ui::around(Msg::ClosePopup), container(self.combined_projects(t)).padding(Padding { top: r.y + r.height + 4.0, left, ..Padding::ZERO })].into();
        }
        let Some(thread) = self.active_thread.as_deref().and_then(|id| self.thread(id)) else {
            return space().into();
        };
        let r = self.pill_at.get(&popup.kind).copied();
        if popup.kind == PopupKind::Details {
            // The details card itself, hanging under its button and ending where the button ends.
            let Some(p) = self.project(&thread.project_id) else { return space().into() };
            let (r, w) = (r.unwrap_or_default(), crate::chat::DETAILS);
            let left = (r.x + r.width - w).clamp(8.0, (self.window.width - w - 8.0).max(8.0));
            // There at once: the Electron app's details popover has no transition.
            let card = self.details_card(t, p);
            return stack![ui::around(Msg::ClosePopup), container(card).padding(Padding { top: r.y + r.height + 6.0, left, ..Padding::ZERO })].into();
        }
        // What it shows, how wide it is, and the space inside its edge.
        let (content, w, pad): (El<'a>, f32, f32) = match popup.kind {
            PopupKind::DraftProject => (self.project_popup(t, thread), 320.0, ui::MENU_PAD),
            PopupKind::Access => (self.access_popup(t, thread), 347.0, ui::MENU_PAD),
            PopupKind::Usage => (self.usage_card(t, thread), t.s(crate::meters::USAGE_W), crate::meters::CARD_PAD),
            PopupKind::Context => (self.context_card(t, thread), t.s(crate::meters::CONTEXT_W), crate::meters::CARD_PAD),
            PopupKind::Model => (self.model_popup(t, thread, self.model_list_height()), MODEL_W, 1.0),
            PopupKind::Tune => (self.tune_popup(t, thread), 250.0, ui::MENU_PAD),
            PopupKind::Checkout => (self.checkout_popup(t, thread), 220.0, ui::MENU_PAD),
            PopupKind::Branch => (self.branch_popup(t, thread), 260.0, ui::MENU_PAD),
            PopupKind::Surfaces => match self.project(&thread.project_id) {
                Some(p) => (self.surfaces_popup(t, p), 200.0, ui::MENU_PAD),
                None => return space().into(),
            },
            PopupKind::Approval => (self.approval_popup(t, thread), 216.0, ui::MENU_PAD),
            // `MenuPopup align="end" side="top"` of the arrow beside "Implement".
            PopupKind::Implement => (ui::item("Implement in a new thread").on(Msg::Plan(PlanMsg::ImplementNew)).el(t), 208.0, ui::MENU_PAD),
            PopupKind::DiffScope => (self.diff_scope_popup(t, thread), crate::diff_page::SCOPE_W, ui::MENU_PAD),
            PopupKind::DiffBase => (self.diff_base_popup(t), crate::diff_page::BASE_W, ui::MENU_PAD),
            PopupKind::FileEditors(id) => (self.file_editors_popup(t, id), t.s(200.0), ui::MENU_PAD),
            PopupKind::Crumb(..) => (self.crumb_popup(t, thread), t.s(crate::file_crumbs::MENU), ui::MENU_PAD),
            PopupKind::Page(id) => (self.page_popup(t, id), t.s(crate::browser_page::MENU_W), ui::MENU_PAD),
            PopupKind::Devices(id) => (self.devices_popup(t, id), t.s(crate::browser_page::DEVICES_W), ui::MENU_PAD),
            PopupKind::Details | PopupKind::Thread | PopupKind::Tools | PopupKind::Combined => return space().into(),
        };
        let meter = matches!(popup.kind, PopupKind::Usage | PopupKind::Context);
        let radius = if meter { crate::meters::CARD_RADIUS } else { ui::MENU_RADIUS };
        let left = matches!(popup.kind, PopupKind::Crumb(..)).then_some(Msg::Files(FilesMsg::Crumb(CrumbMsg::Back)));
        let boxed = crate::anim::keys_left(solid(crate::winter::frost(container(content).width(w).padding(pad).style(ui::popover(t, radius)), radius)), left);
        if popup.kind == PopupKind::DraftProject {
            // Under the project's name in the heading, centered on it.
            let r = r.unwrap_or_default();
            let left = (r.x + (r.width - w) / 2.0).clamp(8.0, (self.window.width - w - 8.0).max(8.0));
            let top = r.y + r.height + 6.0;
            let menu = container(boxed).max_height((self.window.height - top - 12.0).clamp(80.0, 320.0));
            return stack![ui::around(Msg::ClosePopup), container(menu).padding(Padding { top, left, ..Padding::ZERO })].into();
        }
        // The strip's menus hang under it; the composer's open over it when they fit there.
        let below = matches!(popup.kind, PopupKind::Checkout | PopupKind::Branch | PopupKind::Surfaces | PopupKind::DiffScope | PopupKind::DiffBase | PopupKind::FileEditors(_) | PopupKind::Crumb(..) | PopupKind::Page(_) | PopupKind::Devices(_)) || r.is_some_and(|r| opens_below(r, self.window.height, self.popup_height(popup.kind, thread)));
        // Left edges line up with the button that opened it, except for the buttons at the right,
        // whose pop-ups end where they end.
        let ends = meter || matches!(popup.kind, PopupKind::Branch | PopupKind::Approval | PopupKind::Implement | PopupKind::FileEditors(_) | PopupKind::Page(_));
        // The Electron app's menus and selects are there at once; its popovers (the model picker,
        // the usage card) grow from 98 %, away from the corner nearest their button.
        let boxed: El<'a> = if grows(popup.kind) { crate::anim::reveal(boxed, t.popover, radius).popover((if ends { 1.0 } else { 0.0 }, if below { 0.0 } else { 1.0 })).into() } else { boxed };
        let left = match r {
            Some(r) if ends => r.x + r.width - w,
            Some(r) => r.x,
            None => 300.0,
        };
        let left = left.clamp(8.0, (self.window.width - w - 8.0).max(8.0));
        // A meter's card stays open while the pointer is on it, and on the way to it.
        let (boxed, gap): (El<'a>, f32) = if meter {
            use crate::meters::MeterMsg;
            let reach = if below { column![space().width(w).height(GAP), boxed] } else { column![boxed, space().width(w).height(GAP)] };
            (mouse_area(reach).on_enter(Msg::Meter(MeterMsg::Over(popup.kind))).on_exit(Msg::Meter(MeterMsg::Away(popup.kind))).into(), 0.0)
        } else {
            (boxed, GAP)
        };
        let place = container(boxed).width(Length::Fill).height(Length::Fill);
        let place = match r {
            Some(r) if below => place.padding(Padding { top: r.y + r.height + gap, left, right: 0.0, bottom: 0.0 }),
            Some(r) => place.align_bottom(Length::Fill).padding(Padding { top: 0.0, left, right: 0.0, bottom: (self.window.height - r.y + gap).max(0.0) }),
            None => place.align_bottom(Length::Fill).padding(Padding { top: 0.0, left, right: 0.0, bottom: 140.0 }),
        };
        if popup.hover {
            return place.into();
        }
        stack![ui::around(Msg::ClosePopup), place].into()
    }

    /// The projects a new thread can go to, and Add project.
    fn project_popup<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let mut list = Column::new().spacing(1);
        for p in self.store.state.projects.iter().filter(|p| !p.hidden && !p.computer) {
            let chosen = p.id == thread.project_id;
            let path = if p.remote.is_some() { self.location(p) } else { p.path.display().to_string() };
            let mut item = ui::item(ellipsize(&p.name, 31)).icon("folder").note(ellipsize(&path, 42)).selected(chosen).on(Msg::DraftProject(p.id.clone()));
            if chosen {
                item = item.trail(icon("check", t.s(14.0), t.primary_text));
            }
            list = list.push(item.el(t));
        }
        column![smooth_fit(t, list, key_of(&"pick-project")), ui::menu_rule(t), ui::item("Add project").icon("folder-plus").on(Msg::TogglePathInput).el(t)].into()
    }

    /// Where a new thread works: in the project's folder as it is, or in a worktree of its own.
    fn checkout_popup<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let own = thread.worktree.is_some();
        let mut rows = vec![ui::item(if own { "Worktree" } else { "Current checkout" }).icon("folder").selected(true).on(Msg::ClosePopup).el(t)];
        if !own && self.movable(&thread.id) {
            rows.push(ui::item("New worktree").icon("git-fork").on(Msg::CreateWorktree(thread.id.clone())).el(t));
        }
        Column::with_children(rows).spacing(1).into()
    }

    /// The project's local branches; picking one switches to it.
    fn branch_popup<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let current = self.git.get(&thread.project_id).and_then(|g| g.branch.as_deref());
        let branches = self.panel.git.get(&thread.project_id).map(|f| f.branches.as_slice()).unwrap_or_default();
        let mut list = Column::new().spacing(1);
        if branches.is_empty() {
            list = list.push(ui::item("No local branches").el(t));
        }
        for b in branches {
            let on = current == Some(b.as_str());
            let mut item = ui::item(ellipsize(b, 34)).icon("git-branch").selected(on);
            if !on {
                item = item.on(Msg::Panel(crate::panel::PanelMsg::Switch(thread.project_id.clone(), b.clone())));
            }
            list = list.push(item.el(t));
        }
        container(smooth_fit(t, list, key_of(&("pick-branch", &thread.project_id)))).max_height(t.s(232.0)).into()
    }

    /// The answers that are no buttons of the approval itself (`ComposerPendingApprovalActions`).
    fn approval_popup<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let Some(ask) = self.approval_ask(&thread.id) else { return space().into() };
        let mut list = Column::new().spacing(1);
        for offer in ask.offered().into_iter().filter(|offer| crate::chat::in_approval_menu(offer.decision)) {
            let mut item = ui::item(offer.label).on(Msg::Answer(thread.id.clone(), ask.id.clone(), offer.decision));
            if !offer.warning.is_empty() {
                item = item.icon("triangle-alert");
            }
            list = list.push(ui::tip(t, item.el(t), offer.warning, None, Position::Top));
        }
        list.into()
    }

    /// What the agent may do without asking: each choice with what it means under it.
    fn access_popup<'a>(&'a self, t: Tokens, thread: &'a Thread) -> El<'a> {
        let mut col = column![container(menu_head(t, "Access")).center_y(t.s(HEAD_H)).padding([0, 10])];
        for a in Access::ALL {
            let chosen = thread.access == a;
            let mark = container(icon(access_icon_name(a), t.s(16.0), if chosen { t.foreground } else { t.muted_foreground })).center_y(t.s(20.0));
            let words = column![container(text(a.label()).size(t.s(14.0)).font(uifont::medium())).center_y(t.s(20.0)), text(a.hint()).size(t.s(12.0)).color(t.muted_foreground)].spacing(2).width(Length::Fill);
            col = col.push(menu_row(t, row![mark, words, container(check(t, chosen)).center_y(t.s(20.0))].spacing(10), chosen, Msg::PickAccess(a)));
        }
        col.into()
    }

    /// The model list's height: 303 px, less when the window is short, so the picker fits on the
    /// roomier side of its button.
    fn model_list_height(&self) -> f32 {
        let room = match self.pill_at.get(&PopupKind::Model) {
            Some(r) => r.y.max(self.window.height - r.y - r.height),
            None => self.window.height,
        };
        (room - MODEL_SEARCH_H - 2.0 - GAP - 8.0).clamp(110.0, MODEL_LIST_H)
    }

    /// The models in the picker: those of the agent in view, or all that a search finds, by their
    /// nicknames as well as by their own names. Starred ones come first.
    fn models_listed(&self) -> Vec<catalog::ModelInfo> {
        let st = self.settings();
        let sought = self.model_query.to_lowercase();
        let starred = |m: &catalog::ModelInfo| st.favorites.iter().any(|id| id == m.id);
        let mut all = catalog::models();
        all.retain(|m| match self.rail {
            _ if !sought.is_empty() => std::iter::once(m.name).chain(st.nickname(m.id)).any(|name| name.to_lowercase().contains(&sought)),
            Rail::Starred => starred(m),
            Rail::Of(p) => m.provider == p,
        });
        all.sort_by_key(|m| !starred(m));
        all
    }

    /// The picker's list above the one in view, or below it, round the ends.
    pub(crate) fn rail_beside(&self, by: isize) -> Rail {
        let all: Vec<Rail> = std::iter::once(Rail::Starred).chain(RAILS.map(Rail::Of)).collect();
        let at = all.iter().position(|r| *r == self.rail).unwrap_or(0);
        all[(at as isize + by).rem_euclid(all.len() as isize) as usize]
    }

    /// The nth of them that can be picked.
    pub(crate) fn nth_model(&self, n: usize) -> Option<&'static str> {
        self.models_listed().into_iter().filter(|m| self.provider_available(m.provider)).nth(n).map(|m| m.id)
    }

    fn model_popup<'a>(&'a self, t: Tokens, thread: &'a Thread, list_h: f32) -> El<'a> {
        let fav = &self.settings().favorites;
        let hair = fade(t.border, 0.7);
        // The rail: favorites, then every agent. A bar at its edge marks the one in view.
        let rail_btn = |mark: El<'a>, r: Rail, hint: String| -> El<'a> {
            let on = self.rail == r;
            let locked = matches!(r, Rail::Of(p) if !self.provider_available(p));
            let mut face = stack![container(mark).center(t.s(36.0))];
            if locked {
                face = face.push(container(icon("lock", t.s(10.0), t.muted_foreground)).align_right(t.s(36.0)).align_bottom(t.s(36.0)).padding(3));
            }
            let b = crate::anim::hover(button(face).padding(0).on_press(Msg::SetRail(r)).style(|_, _| button::Style::default()), fade(t.foreground, 0.1), 8.0);
            let bar = container(space().width(3).height(20)).style(move |_| container::Style {
                background: Some(Background::Color(if on { t.primary } else { Color::TRANSPARENT })),
                border: Border { radius: iced::border::left(99.0), ..Default::default() },
                ..Default::default()
            });
            row![space().width(4), ui::tip(t, b, hint, None, Position::Left), space().width(1), bar].align_y(Alignment::Center).into()
        };
        let mut rail = column![
            rail_btn(crate::icons::icon_filled("star", t.s(20.0), t.foreground).into(), Rail::Starred, "Favorites".to_owned()),
            container(ui::rule_of(hair)).padding([0, 4]),
        ]
        .spacing(4);
        for p in RAILS {
            let hint = if self.provider_available(p) { p.label().to_owned() } else { format!("{}: not set up", p.label()) };
            rail = rail.push(rail_btn(crate::icons::provider_logo(crate::pages::logo_id(p), t.s(20.0), t), Rail::Of(p), hint));
        }

        let field = crate::fields::input("Search models...", &self.model_query, Msg::ModelQuery, |i| i.id(MODEL_SEARCH_ID).font(uifont::current()).size(t.s(14.0)).padding(0).style(move |_, s| ui::bare_style(t, s)));
        let search = column![row![icon("search", t.s(16.0), fade(t.muted_foreground, 0.55)), field].spacing(4).align_y(Alignment::Center).height(t.s(26.0)), space().height(6), ui::rule_of(t.primary)];
        let search = container(search).padding(Padding { top: 10.0, right: 12.0, bottom: 0.0, left: 12.0 }).height(MODEL_SEARCH_H);

        let mut list = Column::new().spacing(2);
        let listed = self.models_listed();
        if listed.is_empty() {
            let words = if self.rail == Rail::Starred && self.model_query.is_empty() { "Star a model to pin it here." } else { "No models found" };
            list = list.push(container(text(words).size(t.s(12.0)).color(t.muted_foreground)).padding(12));
        }
        // The number keys go by those that can be picked.
        let mut numbers = 0..;
        for m in listed {
            let nick = self.settings().nickname(m.id);
            let locked = !self.provider_available(m.provider);
            let chosen = in_use(thread, &m);
            let starred = fav.iter().any(|f| f == m.id);
            let by = if locked { format!("{} is not installed: set it up", m.provider.label()) } else { m.provider.label().split(' ').next().unwrap_or("").to_owned() };
            // A model with a nickname is listed by it, and keeps its own name beside its agent's.
            let by = if nick.is_some() && !locked { format!("{by} · {}", m.name) } else { by };
            let words = column![
                fit(nick.unwrap_or(m.name), t.s(13.0)).line(t.s(17.0)).font(uifont::medium()).color(if locked { t.muted_foreground } else { t.foreground }).width(Length::Fill),
                row![model_mark_at(t, m.provider, Some(m.id), 12.0), fit(by, t.s(12.0)).line(t.s(16.5)).color(fade(t.muted_foreground, 0.7)).width(Length::Fill)].spacing(6).align_y(Alignment::Center),
            ]
            .spacing(4)
            .width(Length::Fill);
            let mut tail = row![].spacing(6).align_y(Alignment::Center);
            if locked {
                tail = tail.push(icon("lock", t.s(12.0), t.muted_foreground));
            } else {
                tail = tail.push(numbers.next().and_then(|n| keys::hint(keys::Action::Nth(n))).map(|combo| ui::kbd(t, combo)));
            }
            let star = if starred { crate::icons::icon_filled("star", t.s(12.0), t.warning) } else { icon("star", t.s(12.0), t.muted_foreground) };
            let star = crate::anim::hover(button(container(star).center(t.s(24.0))).padding(0).on_press(Msg::ToggleFavorite(m.id.to_owned())).style(|_, _| button::Style::default()), t.accent, 8.0);
            tail = tail.push(ui::tip(t, star, if starred { "Remove from favorites" } else { "Add to favorites" }, None, Position::Top));
            // A model whose agent is missing leads to where it can be set up.
            let msg = if locked { Msg::GoSection(Section::Providers) } else { Msg::PickModel(m.id.to_owned()) };
            let line = menu_row(t, row![words, tail].spacing(8).align_y(Alignment::Center), chosen, msg);
            // Right-click: the model's own menu, where it is given a nickname.
            list = list.push(mouse_area(line).on_right_press(Msg::OpenModelMenu(m.id.to_owned())));
        }
        // As tall as the list beside it: on a short window the agents scroll.
        let rail = iced::widget::scrollable(container(rail).padding([4, 0]))
            .direction(iced::widget::scrollable::Direction::Vertical(iced::widget::scrollable::Scrollbar::hidden()))
            .height(MODEL_SEARCH_H + list_h);
        let rail = container(rail).width(44).style(move |_| container::Style { background: Some(Background::Color(fade(t.muted, 0.3))), border: Border { radius: iced::border::left(ui::MENU_RADIUS - 1.0), ..Default::default() }, ..Default::default() });
        let list = container(smooth(t, container(list).padding(Padding { top: 10.0, right: 12.0, bottom: 10.0, left: 12.0 }), key_of(&self.rail), false)).height(list_h);
        let body = container(column![search, list]).width(Length::Fill).style(move |_| container::Style {
            background: Some(Background::Color(fade(t.muted, 0.4))),
            border: Border { radius: iced::border::right(ui::MENU_RADIUS - 1.0), ..Default::default() },
            ..Default::default()
        });
        let line = container(space().width(1)).height(MODEL_SEARCH_H + list_h).style(move |_| surface(hair, Color::TRANSPARENT, 0.0));
        row![rail, line, body].into()
    }

    /// Right-click on a model of the picker: its nickname, given, changed or taken away. The
    /// project menu's own way of renaming (`view.rs`): a field and Save, in the menu itself.
    pub fn model_menu_overlay<'a>(&'a self, t: Tokens, menu: &'a ModelMenu) -> El<'a> {
        let nick = self.settings().nickname(&menu.model_id);
        let it = |name: &'static str, label: &'static str, msg: Msg| ui::item(label).icon(name).on(msg);
        let (rows, height): (Vec<El<'a>>, f32) = match &menu.naming {
            None => {
                let mut rows = vec![it("pencil", if nick.is_some() { "Change nickname…" } else { "Give nickname…" }, Msg::NicknameEdit).el(t)];
                if nick.is_some() {
                    rows.push(it("rotate-ccw", "Reset nickname", Msg::NicknameReset).el(t));
                }
                let n = rows.len() as f32;
                (rows, n * 28.0 + 8.0)
            }
            Some(name) => {
                let own = catalog::find_model(&menu.model_id).map_or(menu.model_id.as_str(), |m| m.name);
                let field = crate::fields::input("Nickname", name, Msg::NicknameInput, |i| {
                    i.id(NICKNAME_ID).font(uifont::current()).on_submit(Msg::NicknameSave).size(t.s(14.0)).padding(6).style(move |_, s| input_style(t, s))
                });
                (vec![ui::menu_label(t, format!("Nickname for {own}")), container(field).padding(4).into(), it("check", "Save", Msg::NicknameSave).el(t)], 112.0)
            }
        };
        ui::floating(t, self.window, ui::menu(t, 230.0, rows), menu.at, iced::Size::new(t.s(230.0), t.s(height)), Msg::CloseModelMenu)
    }

    /// About how tall a pop-up is, to choose the side of its button it opens on.
    fn popup_height(&self, kind: PopupKind, thread: &Thread) -> f32 {
        match kind {
            PopupKind::Model => MODEL_SEARCH_H + MODEL_LIST_H + 2.0,
            PopupKind::Tune => crate::tune::popup_height(thread),
            PopupKind::Access => 256.0,
            PopupKind::Usage | PopupKind::Context => 260.0,
            // A row for each answer in the menu.
            PopupKind::Approval => {
                let rows = self.approval_ask(&thread.id).map_or(2, |ask| ask.offered().iter().filter(|offer| crate::chat::in_approval_menu(offer.decision)).count());
                2.0 * ui::MENU_PAD + 28.0 * rows as f32
            }
            PopupKind::Implement => 2.0 * ui::MENU_PAD + 28.0,
            PopupKind::DraftProject | PopupKind::Checkout | PopupKind::Branch | PopupKind::Surfaces | PopupKind::Details | PopupKind::Thread | PopupKind::Tools | PopupKind::Combined | PopupKind::DiffScope | PopupKind::DiffBase | PopupKind::FileEditors(_) | PopupKind::Crumb(..) | PopupKind::Page(_) | PopupKind::Devices(_) => 0.0,
        }
    }
}

/// Pop-ups open above their button; below only when it does not fit above
/// and there is more room below (a new thread's composer near the top).
fn opens_below(button: iced::Rectangle, window_h: f32, height: f32) -> bool {
    let above = button.y - GAP;
    let under = window_h - button.y - button.height - GAP;
    above < height && under > above
}

/// "5 min", "2 h 14 min", "3 d 4 h".
pub fn ago_long(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min", secs / 60),
        3600..=86_399 => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
        _ => format!("{} d {} h", secs / 86_400, secs % 86_400 / 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picker_opens_below_only_when_it_cannot_fit_above() {
        let h = MODEL_SEARCH_H + MODEL_LIST_H + 2.0;
        // A chat's composer at the bottom: above.
        assert!(!opens_below(iced::Rectangle::new(iced::Point::new(60.0, 800.0), iced::Size::new(200.0, 28.0)), 900.0, h));
        // A new thread's composer near the top of a short window: below.
        assert!(opens_below(iced::Rectangle::new(iced::Point::new(60.0, 190.0), iced::Size::new(200.0, 28.0)), 660.0, h));
        // Too little room either way: the roomier side.
        assert!(!opens_below(iced::Rectangle::new(iced::Point::new(60.0, 300.0), iced::Size::new(200.0, 28.0)), 500.0, h));
    }
}
