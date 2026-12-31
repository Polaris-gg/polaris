//! The chat as a whole: its bar, the lane the talk goes in, and where the details stand.

use super::*;
use iced::widget::column;

pub(super) const LANE_MIN: f32 = 640.0;

/// Where the chat's column goes in a main area `room` wide: (left, width). It gets no wider than
/// `most`, and stays centered while the details card fits beside it, then moves left as far as it
/// must, then narrows (`chatCanvasLayout.ts`).
pub(super) fn lane_frame(room: f32, details: bool, most: f32) -> (f32, f32) {
    let right = if details { room - DETAILS - DETAILS_GAP - DETAILS_CLEARANCE } else { room - PAD };
    let width = most.min(right - PAD).max(0.0);
    let left = ((room - width) / 2.0).min(right - width).max(PAD);
    (left, width)
}

/// The details card stands beside the chat only while a readable column fits next to it
/// (`threadDetailsCardLayout.ts`); with less room it opens from its button, over the chat.
pub(super) fn details_fit(room: f32) -> bool {
    room - DETAILS - DETAILS_GAP - DETAILS_CLEARANCE - PAD >= LANE_MIN
}

/// Electron marks the inline project menu with a dotted underline.
pub(super) struct ProjectUnderline(Color, bool);

impl canvas::Program<Msg> for ProjectUnderline {
    type State = ();

    fn draw(&self, _: &(), renderer: &iced::Renderer, _: &iced::Theme, bounds: iced::Rectangle, cursor: iced::mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let y = bounds.height - 2.0;
        if self.1 || cursor.is_over(bounds) {
            frame.fill_rectangle(iced::Point::new(0.0, y), iced::Size::new(bounds.width, 1.0), self.0);
        } else {
            let ink = Color { a: 0.4, ..self.0 };
            for x in (1..bounds.width as usize).step_by(4) {
                frame.fill(&canvas::Path::circle(iced::Point::new(x as f32, y), 1.0), ink);
            }
        }
        vec![frame.into_geometry()]
    }
}

impl crate::still::Shape for ProjectUnderline {
    fn look(&self, _: &(), over: bool) -> u64 {
        crate::still::look_of((crate::still::ink(self.0), self.1 || over))
    }
}

impl App {
    pub(crate) fn chat_pane<'a>(&'a self, t: Tokens) -> El<'a> {
        let Some(thread) = self.active_thread.as_deref().and_then(|id| self.thread(id)) else {
            // `NoActiveThreadState.tsx`
            let words = column![
                text("Pick a thread to continue").size(t.s(20.0)).font(uifont::semibold()),
                text("Select an existing thread or create a new one to get started.").size(t.s(14.0)).color(t.muted_foreground),
            ]
            .spacing(8)
            .align_x(Alignment::Center);
            let head: El<'a> = text("No active thread").size(t.s(12.0)).color(fade(t.muted_foreground, 0.5)).into();
            return column![self.bar(t, head, space().into()), ui::line(t), container(words).center(Length::Fill)].into();
        };
        let project = self.project(&thread.project_id);
        let docked = project.filter(|_| self.settings().show_right_panel);
        let panel = |p| self.right_panel(t, p, thread, self.panel_switches(t, thread, project));
        if let Some(p) = docked.filter(|_| self.panel.maximized) {
            return panel(p);
        }
        // One thread or two side by side (`split.rs`), from the left.
        let mut sides = vec![thread];
        if let Some(other) = self.beside_thread() {
            sides.insert(if self.beside.as_ref().is_some_and(|b| b.left) { 0 } else { 1 }, other);
        }
        let (last, slides) = (sides.len() - 1, self.slides());
        let sides = sides.into_iter().enumerate().map(|(i, th)| (key_of(&th.id), self.has_focus(th), self.chat_side(t, th, i == 0, i == last, docked.is_some()))).collect();
        let look = crate::split::Look { paper: t.background, line: t.border, mark: t.primary, bar: t.s(BAR), fades: self.backdrop().is_none() && self.glass().is_none() };
        // The window's own buttons lie over the title bars of two: they belong to neither.
        let corners: El<'a> = match last {
            0 => space().into(),
            _ => {
                let all = Row::new().push(self.sidebar_hidden().then(|| self.sidebar_switch(t))).push(space::horizontal()).push((docked.is_none() && !slides).then(|| caption_buttons(t)));
                container(all.align_y(Alignment::Center)).center_y(t.s(BAR)).width(Length::Fill).into()
            }
        };
        let line = row![stack![crate::split::panes(sides, look), corners]];
        let width = self.panel_width() + EDGE + 1.0;
        let panel = |p| container(panel(p)).width(width).height(Length::Fill);
        // When panels slide the window's buttons keep their corner: they lie over everything.
        // While it moves they have a ground: its switches pass under them.
        let ground = if self.moves(Side::Right) && self.glass().is_none() && self.backdrop().is_none() { t.background } else { Color::TRANSPARENT };
        let corner = iced::border::Radius::default().top_right(crate::cover::INNER_RADIUS);
        let buttons = slides.then(|| {
            let buttons = container(caption_buttons(t)).style(move |_| container::Style { background: Some(ground.into()), border: Border { radius: corner, ..Default::default() }, ..Default::default() });
            container(buttons).center_y(t.s(BAR)).width(Length::Fill).align_x(Alignment::End)
        });
        // The right panel is as tall as the window: the end of the title bar is its own, with its
        // tabs, the layout switches and the window's buttons.
        let Some(p) = docked else {
            let going = project.filter(|_| self.leaving(Side::Right)).map(|p| container(self.going(t, Side::Right, panel(p))).width(Length::Fill).align_x(Alignment::End));
            return stack![line, going, buttons].into();
        };
        // The handle lies over the panel's left line, 4 px to each side of it.
        let handle = container(self.panel_handle(t)).width(Length::Fill).height(Length::Fill).align_x(Alignment::End).padding(Padding { right: width - 4.0, ..Padding::ZERO });
        stack![line.push(self.coming(Side::Right, true, panel(p))), handle, buttons].into()
    }

    /// One thread's chat: its title bar, the messages over the composer, and its terminals.
    /// `first`, `last`: nothing stands left of it, nothing right of it but the right panel.
    pub(super) fn chat_side<'a>(&'a self, t: Tokens, thread: &'a Thread, first: bool, last: bool, docked: bool) -> El<'a> {
        let project = self.project(&thread.project_id);
        let running = self.running.contains_key(&thread.id);
        let lead = self.store.state.lead_of(&thread.id);
        let (left, width, right) = self.lane(project.is_some());
        let place = move |el: El<'a>| -> El<'a> { container(container(el).width(width)).padding(Padding { left, right, ..Padding::ZERO }).width(Length::Fill).into() };
        // Another one has the focus: the composer is only looked at until it is pressed.
        let asleep = !self.has_focus(thread);

        let main: El<'a> = if thread.messages.is_empty() {
            crate::split::resting(self.draft_screen(t, thread, project, running, width, &place), asleep)
        } else {
            let rows = self.timeline(t, thread, width);
            // Its text can be selected (`select.rs`): the area is what scrolls.
            let list = crate::select::area(key_of(&thread.id), place(rows.padding(Padding { top: 16.0, bottom: 8.0, ..Padding::ZERO }).into())).on_select(Msg::Selected);
            let mut body = Column::new();
            if let Some(strip) = self.crew_strip(t, thread) {
                body = body.push(strip);
            }
            let composer = crate::split::resting(self.composer(t, thread, project, running, width, true), asleep);
            let composer = container(place(composer)).padding(Padding { top: 8.0, bottom: 19.0, ..Padding::ZERO });
            let feed = self.feed(t, thread, smooth(t, list, key_of(&thread.id), true), composer.into(), &place);
            let room = iced::Size { height: self.window.height - self.drawer_room(lead), ..self.window };
            crate::minimap::minimap(t, body.push(feed).into(), thread, key_of(&thread.id), left, room, !self.covered())
        };
        // The window's corners over these bars: with two, their buttons lie on top (`chat_pane`).
        let alone = first && last;
        let corner = |at: bool, here: bool| if !at { Corner::Else } else if here { Corner::Here } else { Corner::Kept };
        let bar = self.bar_line(t, self.crumbs(t, thread, project, running), self.chat_switches(t, thread, project, docked, last, !alone), corner(first, alone), corner(last && !docked, alone && !self.slides()));
        // The terminals are under the chat, over its whole width.
        let focused = self.has_focus(thread);
        let going = Some(()).filter(|()| focused && self.leaving(Side::Drawer)).and_then(|()| self.drawer(t, lead, true)).map(|d| container(self.going(t, Side::Drawer, d)).height(Length::Fill).align_y(Alignment::End));
        let main = stack![self.under_details(t, project, main), going];
        column![bar, main].push(self.drawer(t, lead, false).map(|d| self.coming(Side::Drawer, focused, d))).width(Length::Fill).into()
    }

    /// The right panel is docked beside the chat.
    pub(crate) fn docked(&self) -> bool {
        self.settings().show_right_panel && self.active_thread.as_deref().and_then(|id| self.thread(id)).is_some_and(|th| self.project(&th.project_id).is_some())
    }

    /// The room for the chat, or for two of them, as the Electron app counts it: the main area
    /// without the right panel.
    pub(crate) fn chat_area(&self) -> f32 {
        let panel = if self.docked() { self.panel_width() } else { 0.0 };
        (self.main_row() - panel).max(0.0)
    }

    /// How wide that is here. It ends 4 px later than in the Electron app, except beside the
    /// panel, which starts 1 px earlier.
    pub(crate) fn chat_width(&self) -> f32 {
        self.chat_area() + if self.docked() { -1.0 } else { EDGE }
    }

    /// The room of one thread's chat.
    pub(crate) fn chat_room(&self) -> f32 {
        if self.split_shown() { crate::split::half(self.chat_width()) } else { self.chat_area() }
    }

    /// The details card has room beside the chat; otherwise its switch opens it over the chat.
    pub(crate) fn details_fit(&self) -> bool {
        !self.split_shown() && details_fit(self.chat_room())
    }

    /// The details card is in sight beside the chat: it is switched on, it fits, and there is a
    /// project to tell about.
    pub(crate) fn details_shown(&self, with_project: bool) -> bool {
        with_project && self.settings().show_details && self.details_fit()
    }

    /// The chat's column in the main area, or in its half of that: (left padding, width, right
    /// padding).
    pub(crate) fn lane(&self, with_project: bool) -> (f32, f32, f32) {
        let room = self.chat_room();
        let (left, width) = lane_frame(room, self.details_shown(with_project), self.settings().chat_width.most());
        // Our main area starts 1 px further right than the Electron one.
        let (left, whole) = if self.split_shown() { (left, room) } else { ((left - 1.0).max(0.0), self.chat_width()) };
        (left, width, (whole - left - width).max(0.0))
    }

    /// The chat with the thread details card floating at its top right, when that is on.
    pub(super) fn under_details<'a>(&'a self, t: Tokens, project: Option<&'a Project>, main: El<'a>) -> El<'a> {
        let main = stack![container(main).width(Length::Fill).height(Length::Fill)];
        match project.filter(|_| self.details_shown(true)) {
            Some(p) => {
                let edge = if self.docked() { 0.0 } else { EDGE + 1.0 };
                let card = container(crate::anim::reveal(self.details_card(t, p), t.background, 22.0).rise(4.0).duration(0.18))
                    .width(Length::Fill)
                    .align_x(Alignment::End)
                    .padding(Padding { top: DETAILS_GAP, right: DETAILS_GAP + edge, ..Padding::ZERO });
                main.push(card).into()
            }
            None => main.into(),
        }
    }

    /// The title bar's left side (`ChatHeader.tsx`): the thread's live bot, then project / thread,
    /// each a button.
    pub(super) fn crumbs<'a>(&'a self, t: Tokens, thread: &'a Thread, project: Option<&'a Project>, running: bool) -> El<'a> {
        let calm = self.settings().calm;
        let pname = project.map_or("?", |p| p.name.as_str());
        let mood = mood_for(running, thread.updated_at);
        let live = tinted_bot(t, pname, t.s(30.0), mood, !calm, effort_tone(t, Some(thread.level())));
        // An added agent shows the title of the thread it joined.
        let lead = self.store.state.lead_of(&thread.id);
        let title = self.thread(lead).map_or(thread.title.as_str(), |l| l.title.as_str());
        let draft = thread.messages.is_empty() && self.store.state.movable_draft(&thread.id);
        let size = t.s(14.0);
        let crumb = |face: El<'a>, msg: Msg, hint: String| -> El<'a> { ui::tip(t, quiet(container(face).center_y(t.s(24.0)).padding([0, 4]), msg, t.accent, 6.0), hint, None, Position::Bottom) };
        let project_crumb: El<'a> = match project {
            Some(p) => crumb(
                row![project_bot(t, p, t.s(15.0), Mood::Idle, false), fit(p.name.as_str(), size).font(uifont::medium()).color(t.muted_foreground)].spacing(6).align_y(Alignment::Center).into(),
                Msg::NewThread(p.id.clone()),
                format!("New thread in {}", p.name),
            ),
            None => container(text(pname).size(size).font(uifont::medium()).color(t.muted_foreground)).padding([0, 4]).into(),
        };
        let slash = text("/").size(size).color(t.muted_foreground);
        let thread_crumb: El<'a> = if draft {
            container(fit("New thread", size).font(uifont::medium()).color(t.foreground)).padding([0, 4]).into()
        } else if let Some(field) = self.name_field(t, lead, true) {
            container(field).max_width(t.s(320.0)).into()
        } else {
            // The chevron only shows under the pointer; its place is kept.
            let ink = if self.names.wanted(lead) { ui::fade(t.foreground, 0.55) } else { t.foreground };
            let words = row![fit(title, size).font(uifont::medium()).color(ink), space().width(t.s(18.0))].align_y(Alignment::Center);
            let chevron = container(icon("chevron-down", t.s(14.0), t.muted_foreground)).width(Length::Fill).height(Length::Fill).align_x(Alignment::End).align_y(Alignment::Center);
            let title = crumb(iced::widget::hover(words, chevron), Msg::ThreadMenu(MenuMsg::OverChat(thread.id.clone())), "Thread actions".to_owned());
            let title = mouse_area(title).on_right_press(Msg::ThreadMenu(MenuMsg::Open(thread.id.clone(), MenuPage::Main)));
            let here = self.has_focus(thread);
            crate::anim::probe(title, move |r| if here { Msg::PillAt(PopupKind::Thread, r) } else { Msg::Split(SplitMsg::Pill(PopupKind::Thread, r)) })
        };
        // 12 px between the crumbs; the buttons' own 4 px sides are part of it.
        row![live, space().width(4), project_crumb, space().width(4), slash, space().width(4), thread_crumb].align_y(Alignment::Center).into()
    }

    /// The switch for the thread details, pressed while they show. Where the card has no room
    /// beside the chat it opens over it, under this button.
    pub(super) fn details_toggle<'a>(&'a self, t: Tokens, thread: &Thread) -> El<'a> {
        let here = self.has_focus(thread);
        let on = if self.details_fit() { self.settings().show_details } else { here && self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Details) };
        let at = move |r| if here { Msg::PillAt(PopupKind::Details, r) } else { Msg::Split(SplitMsg::Pill(PopupKind::Details, r)) };
        crate::anim::probe(bar_toggle(t, "square-menu", "Toggle thread details", None, on, Msg::Toggle(Flag::Details)), at)
    }

    /// The switch for a thread's terminals.
    pub(super) fn drawer_toggle<'a>(&'a self, t: Tokens, thread: &Thread, project: Option<&'a Project>) -> Option<El<'a>> {
        let open = self.drawer_open(self.store.state.lead_of(&thread.id));
        project.filter(|p| p.remote.is_none()).map(|_| bar_toggle(t, "panel-bottom", "Toggle terminal drawer", keys::hint(Action::Terminal), open, Msg::Term(TermMsg::Flip)))
    }

    pub(super) fn panel_toggle<'a>(&'a self, t: Tokens) -> El<'a> {
        bar_toggle(t, "panel-right", "Toggle right panel", keys::hint(Action::RightPanel), self.settings().show_right_panel, Msg::Toggle(Flag::RightPanel))
    }

    /// The right side of a chat's title bar: the switches for thread details, the terminals, and
    /// the right panel. Beside that one the last two stand in its bar. One of two threads side by
    /// side can be closed.
    pub(super) fn chat_switches<'a>(&'a self, t: Tokens, thread: &Thread, project: Option<&'a Project>, docked: bool, last: bool, split: bool) -> El<'a> {
        let line = Row::new().spacing(4).align_y(Alignment::Center).push(project.map(|_| self.details_toggle(t, thread)));
        let line = if docked { line } else { line.push(self.drawer_toggle(t, thread, project)).push(project.filter(|_| last).map(|_| self.panel_toggle(t))) };
        line.push(split.then(|| bar_toggle(t, "x", "Close this side", None, false, Msg::Split(SplitMsg::Close)))).into()
    }

    /// The same in the right panel's bar, where the first lets the panel fill the main area.
    pub(super) fn panel_switches<'a>(&'a self, t: Tokens, thread: &Thread, project: Option<&'a Project>) -> El<'a> {
        let (name, hint) = if self.panel.maximized { ("minimize-2", "Restore panel size") } else { ("maximize-2", "Maximize panel") };
        let grows = bar_toggle(t, name, hint, None, self.panel.maximized, Msg::Panel(crate::panel::PanelMsg::Maximize));
        Row::new().spacing(4).align_y(Alignment::Center).push(grows).push(self.drawer_toggle(t, thread, project)).push(self.panel_toggle(t)).into()
    }

    /// A new thread (`DraftHeroHeadline.tsx`): the question and the composer together, a little
    /// above the middle.
    pub(super) fn draft_screen<'a>(&'a self, t: Tokens, thread: &'a Thread, project: Option<&'a Project>, running: bool, width: f32, place: &dyn Fn(El<'a>) -> El<'a>) -> El<'a> {
        let calm = self.settings().calm;
        let pname = project.map_or("?", |p| p.name.as_str());
        let computer = project.is_some_and(|p| p.computer);
        let movable = self.movable(&thread.id);
        let size = t.s(if width < 620.0 { 24.0 } else { 30.0 });
        let picker = |label: String, font_size: f32, font: iced::Font| -> El<'a> {
            let open = self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::DraftProject);
            let underline = crate::still::still(ProjectUnderline(t.foreground, open));
            let title = text(label).size(font_size).font(font).wrapping(Wrapping::None);
            let trigger = button(stack![title, underline]).padding(0).on_press(Msg::OpenPopup(PopupKind::DraftProject)).flat(None, Color::TRANSPARENT, t.foreground, 4.0);
            crate::anim::probe(trigger, |r| Msg::PillAt(PopupKind::DraftProject, r))
        };
        let question: El<'a> = if computer {
            text("What should we work on?").size(size).into()
        } else {
            let prefix = if calm { "What’s next in" } else { "What should we build in" };
            let name = ellipsize(pname, 16);
            let project_name: El<'a> = if movable { picker(name, size, uifont::medium()) } else { text(name).size(size).font(uifont::medium()).into() };
            let end = row![project_name, text("?").size(size)].spacing(0).align_y(Alignment::Center);
            let required = (prefix.chars().count() + pname.chars().count().min(16)) as f32 * size * 0.56 + 60.0;
            if width < required {
                column![text(prefix).size(size), end].spacing(4).align_x(Alignment::Center).into()
            } else {
                row![text(prefix).size(size), end].spacing(8).align_y(Alignment::Center).into()
            }
        };
        let below: El<'a> = if thread.seed.is_some() {
            container(text("A summary of the earlier chat goes with your first message").size(t.s(14.0)).color(t.muted_foreground)).center_y(t.s(20.0)).into()
        } else if let Some(p) = project.filter(|p| p.roblox) {
            let setup = row![icon("box", t.s(14.0), t.muted_foreground), text("Connect Roblox Studio").size(t.s(14.0)).font(uifont::medium()).color(t.muted_foreground)].spacing(6).align_y(Alignment::Center);
            quiet(container(setup).center_y(t.s(20.0)).padding([0, 6]), Msg::Roblox(crate::roblox_view::RobloxMsg::Open(p.id.clone())), t.accent, 6.0).into()
        } else if !movable {
            space().height(0).into()
        } else if computer {
            picker("Choose a project".into(), t.s(14.0), uifont::medium())
        } else {
            quiet(container(text(if calm { crate::calm::JUST_CHAT } else { "or start without a project" }).size(t.s(14.0)).font(uifont::medium()).color(t.muted_foreground)).center_y(t.s(20.0)).padding([0, 6]), Msg::ComputerThread(true), t.accent, 6.0).into()
        };
        let heading = column![container(question).center_y(size * 1.2), below].spacing(10).align_x(Alignment::Center);
        let heading = crate::anim::reveal(heading, t.background, 0.0).rise(10.0).duration(0.3);
        let block = column![container(heading).center_x(Length::Fill), self.composer(t, thread, project, running, width, false)].spacing(18);
        // The Electron app puts the block 52 px above the middle: equal room over and under it,
        // and 104 px more under. The pet stands in the room over it, on the heading.
        let pet = container(self.hero_pet(t, thread)).center_x(Length::Fill).height(Length::Fill).align_y(Alignment::End).padding(Padding { bottom: 22.0, ..Padding::ZERO }).clip(true);
        let main: El<'a> = column![place(pet.into()), place(block.into()), space().height(Length::Fill), space().height(104)].into();
        match self.crew_strip(t, thread) {
            Some(strip) => column![strip, main].into(),
            None => main,
        }
    }

    /// The first message of a thread that its timeline shows; the ones before it are to be asked for.
    pub(super) fn shown_from(&self, thread: &Thread) -> usize {
        thread.messages.len().saturating_sub(self.limits.get(&thread.id).copied().unwrap_or(60))
    }
}
