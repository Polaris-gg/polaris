//! The panel's tabs, side by side or stacked, and what can be opened in it.

use super::*;
use iced::widget::column;

/// The strip of tabs, and the open one in it.
pub(super) const STRIP: &str = "panel-tabs";

pub(super) const OPEN_TAB: &str = "panel-tab";

/// Between surfaces under each other, and the height a long one keeps at least.
pub(super) const STACK_GAP: f32 = 10.0;

pub(super) const STACK_LEAST: f32 = 360.0;

/// The title a stacked card starts with, and the room around the card.
pub(super) const CARD_HEAD: f32 = 38.0;

pub(super) const CARD_AROUND: Padding = Padding { left: 8.0, right: 8.0, bottom: STACK_GAP, top: 0.0 };

/// Scrolls the strip as little as it takes until the open tab is in sight (`scrollIntoView` with
/// "nearest").
#[derive(Default)]
pub(super) struct ToOpenTab {
    /// Where the strip is, and how far it is scrolled.
    pub(super) strip: Option<(Rectangle, Vector)>,
    pub(super) tab: Option<Rectangle>,
}

/// How far a strip that is `room` wide and scrolled by `now` has to be scrolled to show what goes
/// `from` here `to` there in it, unless it does.
pub(super) fn nearest(now: f32, room: f32, (from, to): (f32, f32)) -> Option<f32> {
    let by = now.max(to - room).min(from);
    (by != now).then_some(by)
}

impl<T: 'static> Operation<T> for ToOpenTab {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn scrollable(&mut self, id: Option<&Id>, bounds: Rectangle, _: Rectangle, by: Vector, _: &mut dyn operation::Scrollable) {
        if id == Some(&Id::new(STRIP)) {
            self.strip = Some((bounds, by));
        }
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&Id::new(OPEN_TAB)) {
            self.tab = Some(bounds);
        }
    }

    fn finish(&self) -> Outcome<T> {
        let to = self.strip.zip(self.tab).and_then(|((strip, by), tab)| nearest(by.x, strip.width, (tab.x - strip.x, tab.x + tab.width - strip.x)));
        match to {
            Some(x) => Outcome::Chain(Box::new(operation::scrollable::scroll_to(Id::new(STRIP), operation::scrollable::AbsoluteOffset { x: Some(x), y: None }))),
            None => Outcome::None,
        }
    }
}

impl App {
    /// The panel is in sight, its launcher is what it shows, and nothing lies over the window:
    /// a surface's letter opens it.
    pub(super) fn launcher_listens(&self) -> bool {
        let project = self.active_thread.as_deref().and_then(|id| self.thread(id)).and_then(|th| self.project(&th.project_id));
        let menu = self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Surfaces);
        let covered = self.modal_open() || self.menu.is_some() || self.thread_menu.is_some() || self.filter_open || (self.popup.is_some() && !menu);
        self.page == Page::Chat && project.is_some() && self.settings().show_right_panel && (self.panel.active.is_none() || menu) && !covered
    }

    /// The surface a key typed outside every field opens: its letter, while the list of surfaces
    /// (or the plus button's menu) is in sight.
    pub(crate) fn launcher_surface(&self, typed: &str) -> Option<Surface> {
        let project = self.active_thread.as_deref().and_then(|id| self.thread(id)).and_then(|th| self.project(&th.project_id))?;
        Surface::for_letter(typed).filter(|s| self.launcher_listens() && self.blocked(*s, project).is_none())
    }

    /// Why a surface cannot be opened for this project, if it cannot.
    pub(super) fn blocked(&self, s: Surface, p: &Project) -> Option<&'static str> {
        match s {
            Surface::Diff if p.remote.is_some() => Some("Changes are not read on other machines."),
            Surface::Diff if !self.git.contains_key(&p.id) => Some("This project is not a git repository."),
            Surface::Files | Surface::Terminal(_) if p.remote.is_some() => Some("The folder is on another machine."),
            Surface::Git if p.remote.is_some() => Some("Git is not read on other machines."),
            _ => None,
        }
    }

    /// Shows a surface beside the chat, whatever is on screen now.
    pub(crate) fn show_surface(&mut self, s: Surface) {
        (self.page, self.popup) = (Page::Chat, None);
        if !self.settings().show_right_panel {
            self.store.state.settings.show_right_panel = true;
            self.save_soon = true;
        }
        self.panel.open(s);
    }

    /// Gives a new surface the tab next to another one's, also where that belongs to a thread that
    /// is not on screen. `shown`: it is in view.
    pub(crate) fn open_beside(&mut self, from: Surface, new: Surface, shown: bool) {
        if let Some(away) = self.terms.away_with(from) {
            return away.add_beside(from, new);
        }
        let at = self.panel.tabs.iter().position(|s| *s == from).map_or(self.panel.tabs.len(), |at| at + 1);
        self.panel.tabs.insert(at, new);
        if shown {
            self.panel.open(new);
        }
    }

    /// What was in this tab is gone, on whichever thread's screen it is.
    pub(crate) fn close_anywhere(&mut self, s: Surface) {
        if let Some(away) = self.terms.away_with(s) {
            away.forget(s);
        }
        self.close_tabs(vec![s], None);
    }

    /// Closes these tabs, and with the last one the panel. `then`: the tab in view after that.
    pub(crate) fn close_tabs(&mut self, closed: Vec<Surface>, then: Option<Surface>) {
        let before = self.panel.tabs.len();
        for s in closed {
            self.panel.close(s);
            match s {
                Surface::Diff => self.diffs.close(),
                Surface::File(id) => self.files.close(id),
                Surface::Terminal(group) => self.term_group_end(group),
                Surface::Browser(id) => self.web.close(id),
                _ => {}
            }
            if self.panel.tab_hover == Some(s) {
                self.panel.tab_hover = None;
            }
        }
        if let Some(s) = then {
            self.panel.open(s);
        }
        // One of another thread leaves the panel as it is.
        if self.panel.tabs.is_empty() && before > 0 {
            (self.panel.maximized, self.panel.dragging) = (false, false);
            self.store.state.settings.show_right_panel = false;
            self.save_soon = true;
        }
    }

    /// Runs after every message: another tab that opened comes into sight in the strip.
    pub(crate) fn strip_sync(&mut self) -> Task<Msg> {
        let there = self.page == Page::Chat && self.active_thread.is_some() && self.settings().show_right_panel;
        let open = self.panel.active.filter(|_| there);
        let other = open != std::mem::replace(&mut self.panel.sought, open);
        if other && open.is_some() { iced::advanced::widget::operate(ToOpenTab::default()) } else { Task::none() }
    }

    /// The handle over the panel's left line: 8 px to grab, a line that lights up under the
    /// pointer and takes the primary color while it is held (`RightPanelResizeHandle.tsx`).
    pub(crate) fn panel_handle<'a>(&'a self, t: Tokens) -> El<'a> {
        let line = |ink: Color| container(container(space().width(1)).height(Length::Fill).style(move |_| surface(ink, Color::TRANSPARENT, 0.0))).center_x(8).height(Length::Fill);
        let grip: El<'a> = if self.panel.dragging { line(fade(t.primary, 0.6)).into() } else { iced::widget::hover(line(Color::TRANSPARENT), line(t.border)) };
        mouse_area(grip).on_press(Msg::Panel(PanelMsg::Drag(true))).interaction(iced::mouse::Interaction::ResizingHorizontally).into()
    }

    /// The row of tabs, where the title bar is: one chip per open surface and a plus for more.
    /// It drags the window like the rest of the title bar.
    pub(super) fn tab_bar<'a>(&'a self, t: Tokens, p: &'a Project, thread: &'a Thread, controls: El<'a>) -> El<'a> {
        let mut tabs = Row::new().spacing(4).align_y(Alignment::Center);
        for s in &self.panel.tabs {
            let live = match s {
                Surface::Agents => self.working_in(&p.id) > 0,
                Surface::Activity => self.running.contains_key(&thread.id),
                Surface::Tests => self.tests_open(&thread.id),
                Surface::Subagent => self.sub_shown().is_some_and(|(_, sub)| sub.status == polaris_core::model::SubStatus::Running),
                // (What was typed goes into it in a moment.)
                Surface::File(id) => self.files.get(*id).is_some_and(crate::file_tab::OpenFile::unsaved),
                _ => false,
            };
            let tab = container(self.tab(t, *s, live));
            tabs = tabs.push(if self.panel.active == Some(*s) { tab.id(OPEN_TAB) } else { tab });
        }
        let open = self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Surfaces);
        let plus = IconBtn::new("plus").small().active(open).on(Msg::OpenPopup(PopupKind::Surfaces)).el(t, "Add panel surface", None, Position::Bottom);
        let plus = crate::anim::probe(plus, |r| Msg::PillAt(PopupKind::Surfaces, r));
        // Several tabs could push the plus out of sight: it then stands beside the strip.
        let mut pinned = None;
        match self.panel.tabs.len() {
            0 => {}
            1 => tabs = tabs.push(plus),
            _ => pinned = Some(plus),
        }
        let line = Line { down: false, grip: f32::INFINITY, side: f32::INFINITY, inset: Padding::ZERO, radius: 8.0, ink: t.primary };
        let tabs = reorder(tabs, self.panel.tabs.clone(), line, |s, other, after| Msg::Panel(PanelMsg::Move(s, other, after)));
        let hidden = scrollable::Scrollbar::new().width(0).scroller_width(0);
        let strip = scrollable(container(tabs).center_y(t.s(BAR))).id(STRIP).direction(scrollable::Direction::Horizontal(hidden)).width(Length::Fill);
        let mut line = Row::new().align_y(Alignment::Center);
        line = if self.panel.maximized && self.sidebar_hidden() {
            // Alone in the window, the panel's bar also holds the sidebar's switch.
            line.push(container(IconBtn::new("panel-left").on(Msg::ToggleSidebar).el(t, "Toggle sidebar", crate::keys::hint(crate::keys::Action::Sidebar), Position::Bottom)).padding(Padding { left: self.corner_left(13.0), right: 11.0, ..Padding::ZERO }))
        } else {
            line.push(space().width(8))
        };
        let mut line = line.push(strip).push(space().width(8));
        if let Some(plus) = pinned {
            let on = self.panel.stacked();
            line = line.push(plus).push(space().width(4)).push(IconBtn::new("rows-3").active(on).on(Msg::Panel(PanelMsg::ToggleStack)).el(t, if on { "Show one tab at a time" } else { "Show all tabs under each other" }, None, Position::Bottom)).push(space().width(4));
        }
        // Beside a chat that has the window's buttons lie on top (`chat_pane`).
        let kept = self.slides() && !self.panel.maximized;
        let line = line.push(controls).push(space().width(12)).push(if kept { space().width(crate::view::CAPTIONS).into() } else { caption_buttons(t) });
        mouse_area(container(line).center_y(t.s(BAR)).width(Length::Fill)).on_press(Msg::DragWindow).on_double_click(Msg::ToggleMaximize).into()
    }

    /// What stands for a surface: its icon, and its name. A file, an agent and a page have their
    /// own.
    pub(super) fn face_of<'a>(&'a self, t: Tokens, s: Surface, size: f32, ink: Color) -> (El<'a>, Cow<'a, str>) {
        let name = match s {
            Surface::File(id) => self.files.get(id).map(|file| Cow::Owned(file.name())),
            Surface::Subagent => self.sub_shown().map(|(_, sub)| Cow::Borrowed(sub.title.as_str())),
            Surface::Terminal(group) => self.terms.title(group).map(Cow::Owned),
            Surface::Browser(id) => self.web.get(id).map(|tab| Cow::Borrowed(tab.title())),
            _ => None,
        };
        let sign = if let Surface::Browser(id) = s { self.web.get(id).and_then(|tab| self.web.sign_of(&tab.place.url)) } else { None };
        match (s, name) {
            (Surface::File(_), Some(name)) => (file_icon(t, &name, size).into(), name),
            (_, Some(name)) if sign.is_some() => (crate::browser_page::sign_view(t, sign, size, ink), name),
            (_, name) => (icon(s.icon(), size, ink).into(), name.unwrap_or(Cow::Borrowed(s.title()))),
        }
    }

    /// One tab: the surface's icon (its close mark under the pointer) and its name. A dot on the
    /// icon says something is going on in it.
    pub(super) fn tab<'a>(&'a self, t: Tokens, s: Surface, live: bool) -> El<'a> {
        let active = self.panel.shown().contains(&s);
        let hovered = self.panel.tab_hover == Some(s);
        let ink = if active || hovered { t.foreground } else { t.muted_foreground };
        let (mark, name) = self.face_of(t, s, t.s(12.0), ink);
        let glyph: El<'a> = if hovered {
            container(icon("x", t.s(12.0), ink)).center(t.s(16.0)).into()
        } else if live {
            let dot = container(space().width(6).height(6)).style(move |_| surface(ink, Color::TRANSPARENT, 99.0));
            stack![container(mark).center(t.s(16.0)), container(dot).width(t.s(16.0)).height(t.s(16.0)).align_x(Alignment::End).align_y(Alignment::End)].into()
        } else {
            container(mark).center(t.s(16.0)).into()
        };
        let close = quiet(glyph, Msg::Panel(PanelMsg::Close(s)), t.muted, 6.0);
        let most = if matches!(s, Surface::File(_)) { 112.0 } else { 160.0 };
        let name = container(fit(name, t.s(12.0)).color(ink)).max_width(t.s(most));
        let face = row![close, name].spacing(2).align_y(Alignment::Center);
        let chip = quiet(container(face).center_y(t.s(24.0)).padding(Padding { left: 6.0, right: 8.0, ..Padding::ZERO }), Msg::Panel(PanelMsg::Open(s)), fade(t.accent, 0.6), 8.0).selected(active, t.accent, None);
        let chip = mouse_area(chip)
            .on_enter(Msg::Panel(PanelMsg::TabHover(s, true)))
            .on_exit(Msg::Panel(PanelMsg::TabHover(s, false)))
            .on_middle_press(Msg::Panel(PanelMsg::Close(s)))
            .on_right_press(Msg::Panel(PanelMsg::TabMenu(s)));
        // Its name may be cut, and be that of another file or page too.
        match self.place_of(s) {
            Some(place) => ui::tip(t, chip, place, None, Position::Bottom),
            None => chip.into(),
        }
    }

    /// Where a file is, or a page.
    pub(super) fn place_of(&self, s: Surface) -> Option<String> {
        match s {
            Surface::File(id) => self.files.get(id).map(|file| file.place()),
            Surface::Browser(id) => self.web.get(id).filter(|tab| !tab.is_empty()).map(|tab| tab.place.url.clone()),
            _ => None,
        }
    }

    /// Right-click on a tab: show it under the others or alone, or close it and others.
    pub(crate) fn tab_menu_overlay<'a>(&'a self, t: Tokens, s: Surface, at: iced::Point) -> El<'a> {
        let (shown, tabs) = (self.panel.shown(), &self.panel.tabs);
        let it = |label: &'static str, msg: PanelMsg| ui::item(label).on(Msg::Panel(msg)).el(t);
        let mut rows = vec![];
        if let Some(place) = self.place_of(s) {
            rows.push(it(if matches!(s, Surface::File(_)) { "Copy path" } else { "Copy address" }, PanelMsg::CopyPath(place)));
        }
        if !shown.contains(&s) {
            rows.push(it("Open below", PanelMsg::OpenUnder(s)));
        }
        if self.panel.stacked() {
            rows.push(it("Show only this tab", PanelMsg::ShowAlone(s)));
            if shown.contains(&s) {
                rows.push(it("Hide, keep the tab", PanelMsg::Hide(s)));
            }
        }
        let mut height = 10.0;
        if !rows.is_empty() {
            rows.push(ui::menu_rule(t));
            height += 9.0 - ui::CONTROL;
        }
        // What there is nothing to do for stays in its place, but does nothing.
        rows.push(it("Close", PanelMsg::Close(s)));
        rows.push(ui::item("Close others").on((tabs.len() > 1).then_some(Msg::Panel(PanelMsg::CloseOthers(s)))).el(t));
        rows.push(ui::item("Close to the right").on((tabs.last() != Some(&s)).then_some(Msg::Panel(PanelMsg::CloseRight(s)))).el(t));
        rows.push(it("Close all", PanelMsg::CloseAll));
        height += rows.len() as f32 * ui::CONTROL;
        ui::floating(t, self.window, ui::menu(t, 200.0, rows), at, iced::Size::new(t.s(200.0), t.s(height)), Msg::Panel(PanelMsg::CloseTabMenu))
    }

    /// The surfaces under each other. With more than fit, the whole panel scrolls.
    pub(super) fn stack_view<'a>(&'a self, t: Tokens, p: &'a Project, thread: &'a Thread) -> El<'a> {
        let shown = self.panel.shown();
        let at = shown.iter().position(|s| self.panel.active == Some(*s)).unwrap_or_default();
        let cards = shown.iter().map(|s| self.stacked_surface(t, *s, p, thread)).collect();
        let room = self.window.height - 2.0 - t.s(BAR) - STACK_GAP;
        let stack = crate::stacked::stacked(cards, room, t.s(STACK_LEAST));
        // A card is held by its title.
        let line = Line { down: true, grip: t.s(CARD_HEAD), side: f32::INFINITY, inset: CARD_AROUND, radius: ui::CARD_RADIUS, ink: t.primary };
        let stack = reorder(stack, shown, line, |s, other, after| Msg::Panel(PanelMsg::Move(s, other, after)));
        let bar = Color { a: 0.5, ..t.muted_foreground };
        container(crate::anim::smooth_scroll_to(stack, key_of(&("panel", "stack", &p.id)), bar, (self.panel.asked, at))).height(Length::Fill).into()
    }

    /// One of several surfaces under each other: a card that starts with its title, and a button
    /// that takes it out.
    pub(super) fn stacked_surface<'a>(&'a self, t: Tokens, s: Surface, p: &'a Project, thread: &'a Thread) -> El<'a> {
        let (mark, name) = self.face_of(t, s, t.s(16.0), t.foreground);
        let title = row![mark, fit(name, t.s(14.0)).font(uifont::semibold()).color(t.foreground).width(Length::Fill)].spacing(8).align_y(Alignment::Center);
        let head = row![title, IconBtn::new("x").small().on(Msg::Panel(PanelMsg::Hide(s))).el(t, "Hide, keep the tab", None, Position::Left)].spacing(8).align_y(Alignment::Center);
        let band = ui::fade(t.foreground, 0.05);
        let head = container(head).center_y(t.s(CARD_HEAD)).padding(Padding { left: 12.0, right: 6.0, ..Padding::ZERO }).width(Length::Fill).style(move |_| container::Style {
            background: Some(Background::Color(band)),
            border: Border { radius: iced::border::top(ui::CARD_RADIUS - 1.0), ..Default::default() },
            ..Default::default()
        });
        let view = container(self.surface_view(t, s, p, thread, true)).padding(Padding { top: 4.0, bottom: 4.0, ..Padding::ZERO });
        let card = container(column![head, ui::rule_of(t.border), view]).padding(1).width(Length::Fill).style(move |_| surface(ui::fade(t.card, 0.4), t.border, ui::CARD_RADIUS));
        container(card).padding(CARD_AROUND).into()
    }

    /// The plus button's menu: every surface, with its letter.
    pub(crate) fn surfaces_popup<'a>(&'a self, t: Tokens, p: &'a Project) -> El<'a> {
        let mut list = Column::new().spacing(1);
        for s in Surface::listed() {
            let item = ui::item(s.title()).icon(s.icon()).hint(t, s.letter().to_string()).selected(self.panel.active == Some(s));
            list = list.push(match self.blocked(s, p) {
                Some(why) => ui::tip(t, item.el(t), why, None, Position::Left),
                None => item.on(Msg::Panel(PanelMsg::Open(s))).el(t),
            });
        }
        list.into()
    }

    /// With no surface open: the list of them, in the middle of the panel.
    pub(super) fn launcher<'a>(&'a self, t: Tokens, p: &'a Project) -> El<'a> {
        let mut list = Column::new().spacing(2);
        for s in Surface::listed() {
            let blocked = self.blocked(s, p);
            let k = if blocked.is_some() { 0.5 } else { 1.0 };
            let key = container(text(s.letter().to_string()).size(t.s(12.0)).font(uifont::medium()).color(fade(t.muted_foreground, k)))
                .center(t.s(20.0))
                .style(move |_| surface(fade(t.muted, k), Color::TRANSPARENT, 4.0));
            let line = row![icon(s.icon(), t.s(16.0), fade(t.foreground, k)), text(s.title()).size(t.s(14.0)).color(fade(t.foreground, k)).width(Length::Fill).wrapping(Wrapping::None), key].spacing(10).align_y(Alignment::Center);
            let body = container(line).center_y(t.s(32.0)).padding([0, 10]).width(Length::Fill);
            list = list.push(match blocked {
                Some(why) => ui::tip(t, body, why, None, Position::Top),
                None => quiet(body, Msg::Panel(PanelMsg::Open(s)), fade(t.accent, 0.6), 8.0).into(),
            });
        }
        let title = container(text("Open a surface").size(t.s(14.0)).font(uifont::medium()).color(t.foreground)).center_x(Length::Fill).center_y(t.s(20.0));
        let block = container(column![title, list].spacing(12)).max_width(t.s(320.0)).padding([24, 0]);
        // Under it as much room as the tabs take over it, so it sits in the middle of the pane.
        container(block).center(Length::Fill).padding(Padding { left: 24.0, right: 24.0, bottom: t.s(BAR), top: 0.0 }).into()
    }

    /// `fits`: only as tall as its content, for several under each other.
    pub(super) fn surface_view<'a>(&'a self, t: Tokens, s: Surface, p: &'a Project, thread: &'a Thread, fits: bool) -> El<'a> {
        let listed = |body: El<'a>| -> El<'a> { scrolled(t, container(body).padding(8).width(Length::Fill), key_of(&("panel", s.key(), &p.id)), fits) };
        match s {
            Surface::Diff => self.diff_page(t, p, thread, fits),
            Surface::Files => self.files_view(t, p, fits),
            Surface::Git => self.git_view(t, p, fits),
            Surface::Agents => listed(self.agents_view(t, thread)),
            Surface::Context => listed(self.context_view(t, thread)),
            Surface::Activity => listed(self.activity_view(t, thread)),
            Surface::Project => listed(self.project_view(t, p)),
            Surface::Subagent => listed(self.subagent_view(t, thread)),
            Surface::Tests => self.tests_view(t, thread),
            Surface::File(id) => self.file_page(t, id, p, fits),
            Surface::Terminal(group) => self.term_tab(t, group, fits),
            Surface::Browser(id) => self.web_page(t, id, fits),
        }
    }
}
