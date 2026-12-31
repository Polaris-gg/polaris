//! The field a message is written in, with its buttons and pills.

use super::*;

pub(super) const COMPOSER_RADIUS: f32 = 22.0;

/// How wide the grip at the left of a queued message is.
pub(super) const GRIP: f32 = 28.0;

/// The composer's top highlight on a dark theme (`dark:after:inset-shadow-2xs` on the outline in
/// `ComposerSurface.tsx`): one px of light just inside the top of the outline, following the
/// corners down. `1`: the card's corner radius.
struct Sheen(Color, f32);

impl canvas::Program<Msg> for Sheen {
    type State = ();

    fn draw(&self, _: &(), renderer: &iced::Renderer, _: &iced::Theme, bounds: iced::Rectangle, _: iced::mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        // The outline's inner edge, and the same edge one px lower: the light lies between them.
        let (w, r) = (bounds.width, (self.1 - 1.0).max(0.0));
        let k = r * 0.5523;
        let at = iced::Point::new;
        let light = canvas::Path::new(|b| {
            b.move_to(at(1.0, 1.0 + r));
            b.bezier_curve_to(at(1.0, 1.0 + r - k), at(1.0 + r - k, 1.0), at(1.0 + r, 1.0));
            b.line_to(at(w - 1.0 - r, 1.0));
            b.bezier_curve_to(at(w - 1.0 - r + k, 1.0), at(w - 1.0, 1.0 + r - k), at(w - 1.0, 1.0 + r));
            b.line_to(at(w - 1.0, 2.0 + r));
            b.bezier_curve_to(at(w - 1.0, 2.0 + r - k), at(w - 1.0 - r + k, 2.0), at(w - 1.0 - r, 2.0));
            b.line_to(at(1.0 + r, 2.0));
            b.bezier_curve_to(at(1.0 + r - k, 2.0), at(1.0, 2.0 + r - k), at(1.0, 2.0 + r));
            b.close();
        });
        frame.fill(&light, self.0);
        vec![frame.into_geometry()]
    }
}

impl crate::still::Shape for Sheen {
    fn look(&self, _: &(), _: bool) -> u64 {
        crate::still::look_of((crate::still::ink(self.0), self.1.to_bits()))
    }
}

/// What Enter does in the composer. `held`: with Ctrl or ⌘, which send the other way while a turn
/// runs (`alternateModifier`). `breaks`: alone it begins a new line, and it takes those to send at
/// all. `first`: nothing was sent in the thread yet.
pub(super) fn on_enter(held: bool, breaks: bool, first: bool) -> Msg {
    match (held, breaks) {
        (false, true) => Msg::NewLine,
        (true, false) if first => Msg::SendAway,
        (true, false) => Msg::SendOther,
        (false, false) | (true, true) => Msg::Send,
    }
}

/// One of the composer's worded buttons (`messageActionPillClassName`): the send button's
/// colour as a pill around `face`, `height` px high with `pad` px at each side.
pub(super) fn pill<'a>(t: Tokens, face: El<'a>, msg: Option<Msg>, pad: f32, height: f32, radius: iced::border::Radius) -> El<'a> {
    let on = msg.is_some();
    let (base, hover) = crate::send::body(t, crate::send::Primary::Send);
    button(container(face).center_y(t.s(height)).padding([0.0, pad]))
        .padding(0)
        .on_press_maybe(msg)
        .style(move |_, status| {
            let fill = if matches!(status, button::Status::Hovered | button::Status::Pressed) { hover } else { base };
            // `disabled:opacity-64`
            let dim = if on { 1.0 } else { 0.64 };
            button::Style {
                background: Some(Background::Color(Color { a: fill.a * dim, ..fill })),
                text_color: Color { a: dim, ..t.primary_foreground },
                border: Border { radius, ..Default::default() },
                ..Default::default()
            }
        })
        .into()
}

/// What such a button says.
pub(super) fn pill_words<'a>(t: Tokens, label: &'a str) -> El<'a> {
    text(label).size(t.s(14.0)).font(uifont::medium()).wrapping(Wrapping::None).into()
}

/// The composer's button while an agent's questions wait: what pressing it does, in words.
pub(super) fn answer_pill<'a>(t: Tokens, label: &'a str, msg: Option<Msg>, compact: bool) -> El<'a> {
    pill(t, pill_words(t, label), msg, if compact { 12.0 } else { 16.0 }, 28.0, 999.0.into())
}

/// "Implement" and its arrow (`data-chat-composer-implement-actions`): the plan that waits is
/// carried out in this thread, or, from the arrow's menu, in a thread of its own.
pub(super) fn implement_split<'a>(t: Tokens) -> El<'a> {
    let round = t.s(16.0);
    let here = pill(t, pill_words(t, "Implement"), Some(Msg::Send), 16.0, 32.0, iced::border::Radius { top_left: round, bottom_left: round, top_right: 0.0, bottom_right: 0.0 });
    let arrow = pill(t, icon("chevron-down", t.s(14.0), t.primary_foreground).into(), Some(Msg::OpenPopup(PopupKind::Implement)), 8.0, 32.0, iced::border::Radius { top_left: 0.0, bottom_left: 0.0, top_right: round, bottom_right: round });
    // `border-l border-message-action-foreground/20`
    let seam = crate::theme::mix_pub(crate::send::body(t, crate::send::Primary::Send).0, t.primary_foreground, 0.2);
    let seam = container(space().width(1).height(t.s(32.0))).style(move |_| surface(seam, Color::TRANSPARENT, 0.0));
    // The menu opens over the arrow and ends where it ends.
    let arrow = ui::tip(t, crate::anim::probe(arrow, |r| Msg::PillAt(PopupKind::Implement, r)), "Implementation actions", None, Position::Top);
    row![here, seam, arrow].align_y(Alignment::Center).into()
}

/// The composer's Build/Plan switch (`ComposerFooterModeControls`): a quiet button that stays
/// lit while the thread plans. `worded`: there is room for its word.
pub(super) fn mode_switch<'a>(t: Tokens, thread_id: &str, plan: bool, worded: bool, room: Room) -> El<'a> {
    let ink = room.ink(t, plan);
    let Sizes { height, pad, gap, size } = room.sizes();
    let mark = size + 2.0;
    let mut line = row![if plan { icon("pencil-ruler", t.s(mark), ink) } else { icon("bot", t.s(mark + 2.0), ink) }].spacing(gap).align_y(Alignment::Center);
    if worded {
        line = line.push(text(if plan { "Plan" } else { "Build" }).size(t.s(size)).font(room.font()).color(ink).wrapping(Wrapping::None));
    }
    let face = quiet(container(line).center_y(t.s(height)).padding([0.0, pad]), Msg::Plan(PlanMsg::Mode(thread_id.to_owned(), !plan)), t.accent, 8.0).selected(plan, t.accent, None);
    ui::tip(t, face, if plan { "Plan mode — click to return to normal build mode" } else { "Default mode — click to enter plan mode" }, None, Position::Top)
}

/// What is tucked under the composer: its lower half shows (`composer-context-strip`).
pub(super) fn strip_under<'a>(t: Tokens, line: Row<'a, Msg>, left: f32) -> El<'a> {
    let bg = if t.dark { Color { a: 0.018, ..Color::WHITE } } else { t.muted };
    let edge = if t.dark { Color { a: 0.07, ..Color::WHITE } } else { t.border };
    let strip = container(line).padding(Padding { top: 4.0, right: 8.0, bottom: 4.0, left }).width(Length::Fill).style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border { color: crate::theme::edge(t.background, edge), width: 1.0, radius: iced::border::bottom(16.0) },
        ..Default::default()
    });
    container(strip).padding([0, 22]).into()
}

/// The room that the composer's controls have (`size` in `ComposerControl.tsx`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Room {
    Full,
    /// Two threads side by side: no arrows, and no lines between.
    Tight,
    /// The strip under a folded composer.
    Small,
}

/// A control's height, its padding at the sides, the gaps in it, and the size of its words.
pub(super) struct Sizes {
    pub(super) height: f32,
    pub(super) pad: f32,
    pub(super) gap: f32,
    pub(super) size: f32,
}

impl Room {
    fn sizes(self) -> Sizes {
        match self {
            Room::Full => Sizes { height: 28.0, pad: 10.0, gap: 6.0, size: 14.0 },
            Room::Tight => Sizes { height: 28.0, pad: 6.0, gap: 6.0, size: 14.0 },
            Room::Small => Sizes { height: 24.0, pad: 7.0, gap: 4.0, size: 12.0 },
        }
    }

    fn ink(self, t: Tokens, on: bool) -> Color {
        let ink = if on { t.foreground } else { t.muted_foreground };
        if self == Room::Small { fade(ink, if on { 0.8 } else { 0.7 }) } else { ink }
    }

    fn font(self) -> iced::Font {
        if self == Room::Small { uifont::current() } else { uifont::medium() }
    }
}

/// One of the composer's quiet buttons (`ComposerControl.tsx`): what it sets, its value, a chevron.
/// Opens `kind` above itself.
pub(super) fn control<'a>(t: Tokens, lead: El<'a>, label: Option<String>, open: bool, kind: PopupKind, hint: &'a str, keys: Option<&'static str>, room: Room) -> El<'a> {
    let Sizes { height, pad, gap, size } = room.sizes();
    let mut line = vec![lead];
    line.extend(label.map(|label| fit(label, t.s(size)).font(room.font()).color(room.ink(t, open)).into()));
    let words = line.len() - 1;
    match room {
        Room::Full => line.push(icon("chevron-down", t.s(14.0), t.muted_foreground).into()),
        Room::Small => line.push(icon("chevron-down", t.s(12.0), fade(t.muted_foreground, 0.5)).into()),
        Room::Tight => {}
    }
    let face = quiet(container(crate::fit::giving(line, words, gap)).center_y(t.s(height)).padding([0.0, pad]), Msg::OpenPopup(kind), t.accent, 8.0).selected(open, t.accent, None);
    let face = iced::widget::mouse_area(face).on_right_press(Msg::OpenPopup(kind));
    // The pop-up opens above this very button.
    crate::anim::probe(ui::tip(t, face, if open { "" } else { hint }, keys, Position::Top), move |r| Msg::PillAt(kind, r))
}

impl App {
    /// The composer (`ChatComposer.tsx`): the text, then model, reasoning and access at the left,
    /// attaching and sending at the right. `width` is the chat column's. `perch`: the pet stands
    /// on its edge.
    pub(crate) fn composer<'a>(&'a self, t: Tokens, thread: &'a Thread, project: Option<&'a Project>, running: bool, width: f32, perch: bool) -> El<'a> {
        let turn = running;
        let running = running || crate::shot::forced_running();
        let hint = fade(t.muted_foreground, 0.75);
        // The other of two threads has its own words and files here, and what is open over the
        // composer is not over this one.
        let here = self.has_focus(thread);
        let (typed, files, quotes) = (self.words_of(thread), self.files_of(thread), self.quotes_in(&thread.id));
        // Folded it is a single line, and its controls are in a strip under it (`feed.rs`).
        let folded = here && perch && self.is_folded(thread);
        // While a list is open over the composer (`mention.rs`), these keys are the list's.
        let (listing, rows) = (self.mention.is_some(), self.mention.as_ref().is_some_and(|m| !m.items.is_empty()));
        let stashed = self.stash_walks();
        // Build or Plan (`ComposerFooterModeControls`), where plan mode is offered.
        let plans = self.plan_offered(thread);
        // Enter alone may begin a new line. A thread that begins with Ctrl+Enter goes on beside
        // the next one.
        let (breaks, first) = (self.settings().send_key.breaks(typed.line_count()), self.unsent(thread));
        let picking = self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Model);
        // The up arrow in an empty composer brings back the thread's prompts, and the down arrow
        // walks forward again (`polaris_core::recall`). Not while the agent waits for an answer,
        // and not into a composer that holds a file, an image or a quote: the old prompt would
        // go out with the new context.
        // The keys of the user's keywords and of the project's actions are theirs: the text
        // takes nothing from them.
        let keyword_keys: Vec<polaris_core::keywords::Combo> = self.settings().keywords.iter().filter(|_| self.settings().keywords_on).filter_map(|k| k.shortcut.clone())
            .chain(self.project(&thread.project_id).into_iter().flat_map(|p| p.scripts.iter().filter_map(|s| s.shortcut.clone())))
            .collect();
        let walking = self.recall.is_some();
        let recalls = (walking || typed.is_empty())
            && files.is_empty()
            && quotes.is_empty()
            && self.queue_edit.is_none()
            && self.asks.get(&thread.id).is_none_or(|asks| asks.is_empty());
        // The two keys of the queue: steer with its first message, rewrite its last.
        let (steers, edits) = (self.steers_next(thread), self.edits_last(thread));
        let caret = typed.cursor();
        let caret = (caret.position.line, caret.position.column, caret.selection.is_some());
        // The size that is picked for what is typed here, and a line of it with the field's edges.
        let (font, size) = uifont::prompt();
        let size = t.s(size);
        let line = (size * BODY_LINE + 8.0).max(t.s(32.0));
        // More lines than the field shows: Page Up and Page Down are its own.
        let tall = typed.line_count() as f32 * size * BODY_LINE > t.s(220.0);
        let chat = thread.id.clone();
        let editor = text_editor(typed);
        let editor = if here { editor.id(crate::app::COMPOSER_ID) } else { editor }
            .font(font)
            .placeholder(if folded { String::new() } else { self.composer_hint(thread) })
            .on_action(Msg::Editor)
            .height(Length::Shrink)
            .min_height(if folded { line } else { t.s(70.0) })
            .max_height(if folded { line } else { t.s(228.0) })
            .size(size)
            .line_height(BODY_LINE)
            .padding(4)
            .key_binding(move |kp| {
                use crate::mention::MentionMsg;
                use iced::keyboard::{Key, key::Named};
                if listing && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    let list = |m: MentionMsg| Some(text_editor::Binding::Custom(Msg::Mention(m)));
                    match &kp.key {
                        Key::Named(Named::Escape) => return list(MentionMsg::Dismiss),
                        Key::Named(Named::ArrowDown) if rows => return list(MentionMsg::Nudge(1)),
                        Key::Named(Named::ArrowUp) if rows => return list(MentionMsg::Nudge(-1)),
                        Key::Named(Named::Enter) if rows => return list(MentionMsg::Take(None)),
                        Key::Named(Named::Tab) if rows && !kp.modifiers.shift() => return list(MentionMsg::Take(None)),
                        _ => {}
                    }
                }
                // The same for the open list of stashed prompts (`stash.rs`).
                if stashed && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    use crate::stash::StashMsg;
                    let list = |m: StashMsg| Some(text_editor::Binding::Custom(Msg::Stash(m)));
                    match &kp.key {
                        Key::Named(Named::ArrowDown) => return list(StashMsg::Nudge(1)),
                        Key::Named(Named::ArrowUp) => return list(StashMsg::Nudge(-1)),
                        Key::Named(Named::Enter) => return list(StashMsg::Take(None)),
                        Key::Named(Named::Backspace) if kp.modifiers.command() => return list(StashMsg::Drop(None)),
                        _ => {}
                    }
                }
                if let Key::Character(c) = &kp.key
                    && c.as_str().eq_ignore_ascii_case("v") && kp.modifiers.command() && !kp.modifiers.shift() && matches!(kp.status, text_editor::Status::Focused { .. })
                {
                    return Some(text_editor::Binding::Custom(Msg::Paste));
                }
                // A shortcut must not also type its character (Alt+1, say) or begin a new line: the
                // window's own listener does what it is for.
                if let Some(keys) = keys::combo(&kp.key, kp.modifiers, kp.text.as_deref())
                    && (keyword_keys.contains(&keys) || keys::action(&keys).is_some_and(|action| match action {
                        Action::SteerQueued => steers,
                        Action::RailUp | Action::RailDown => picking,
                        _ => true,
                    }))
                {
                    return None;
                }
                if recalls && kp.modifiers.is_empty() && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    use polaris_core::recall::Direction;
                    match &kp.key {
                        Key::Named(Named::ArrowUp) => return Some(text_editor::Binding::Custom(Msg::Recall(Direction::Back))),
                        Key::Named(Named::ArrowDown) if walking => return Some(text_editor::Binding::Custom(Msg::Recall(Direction::Forward))),
                        _ => {}
                    }
                }
                // From the start of the draft Alt+Up reaches the queue; from elsewhere in its first
                // line it goes to that start, so a second press does.
                if edits && kp.modifiers == iced::keyboard::Modifiers::ALT && matches!(kp.key, Key::Named(Named::ArrowUp)) && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    match caret {
                        (0, 0, false) => return Some(text_editor::Binding::Custom(Msg::Shortcut(Action::EditQueued))),
                        (0, ..) => return Some(text_editor::Binding::Move(text_editor::Motion::DocumentStart)),
                        _ => {}
                    }
                }
                // Shift+Tab goes from building to planning and back.
                if plans && matches!(kp.key, Key::Named(Named::Tab)) && kp.modifiers.shift() && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    return Some(text_editor::Binding::Custom(Msg::Plan(PlanMsg::ToggleMode)));
                }
                // They go through the messages from here, too (`pageScrollController.ts`).
                if let Key::Named(key @ (Named::PageUp | Named::PageDown)) = &kp.key
                    && !tall && kp.modifiers.is_empty() && matches!(kp.status, text_editor::Status::Focused { .. })
                {
                    return Some(text_editor::Binding::Custom(Msg::Feed(chat.clone(), crate::feed::Scrolled::Page(*key == Named::PageDown))));
                }
                if matches!(kp.key, Key::Named(Named::Enter)) && !kp.modifiers.shift() && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    return Some(text_editor::Binding::Custom(on_enter(kp.modifiers.command(), breaks, first)));
                }
                if matches!(kp.key, Key::Named(Named::Enter)) && kp.modifiers.shift() && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    return Some(text_editor::Binding::Custom(Msg::NewLine));
                }
                text_editor::Binding::from_key_press(kp)
            })
            .style(move |_, _| text_editor::Style { background: Background::Color(Color::TRANSPARENT), border: Border::default(), placeholder: hint, value: t.foreground, selection: t.primary_subtle });
        let editor = crate::fields::editor(editor, &format!("composer:{}", thread.id), typed, Msg::Editor);

        let open = |kind: PopupKind| here && self.popup.as_ref().is_some_and(|p| p.kind == kind);
        // An agent's questions wait: the buttons for them are wider than Send, and the labels
        // at the left make room sooner.
        let asking = self.question_of(&thread.id).filter(|_| !self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread.id));
        // A plan waits for the user's word: "Refine" or "Implement" take the round button's place.
        let answer = if asking.is_some() { None } else { self.plan_answer(thread) };
        // The Build/Plan switch and those wider buttons take their room from the labels.
        let wider = match answer {
            Some(crate::send::PlanAnswer::Implement) => 106.0,
            Some(crate::send::PlanAnswer::Refine) => 42.0,
            None => 0.0,
        } + if plans { 51.0 } else { 0.0 }
            + if self.context_metered(thread) { 36.0 } else { 0.0 };
        let (effort_from, access_from) = if asking.is_some() { (860.0, 860.0) } else { (560.0 + wider, 660.0 + wider) };
        // A narrow column keeps the icons and drops labels from the right. A narrower one (two
        // threads side by side, say) drops the arrows and the lines between too, and what is left
        // is the model's name's: Send stays in view.
        let tight = width < 440.0 + wider;
        let (room, mark) = if folded { (Room::Small, 14.0) } else { (if tight { Room::Tight } else { Room::Full }, 16.0) };
        let model = control(t, crate::popups::model_mark_at(t, thread.provider, thread.model.as_deref(), mark), Some(self.settings().model_label(thread.provider, thread.model.as_deref())), open(PopupKind::Model), PopupKind::Model, "Model", keys::hint(Action::ModelPicker), if room == Room::Tight { Room::Full } else { room });
        let effort = control(t, icon("brain", t.s(mark), room.ink(t, open(PopupKind::Tune))).into(), (width >= effort_from).then(|| thread.reasoning_label()), open(PopupKind::Tune), PopupKind::Tune, "Reasoning", keys::hint(Action::Effort), room);
        let access = control(t, icon(crate::popups::access_icon_name(thread.access), t.s(mark), room.ink(t, open(PopupKind::Access))).into(), (width >= access_from).then(|| thread.access.label().to_owned()), open(PopupKind::Access), PopupKind::Access, "Access", keys::hint(Action::Access), room);
        let sep = || -> El<'a> {
            let (wide, high, apart) = match room {
                Room::Full => (1.0, 16.0, 6),
                Room::Tight => (0.0, 16.0, 0),
                Room::Small => (1.0, 14.0, 6),
            };
            container(container(space().width(wide).height(high)).style(move |_| surface(t.border, Color::TRANSPARENT, 0.0))).padding([0, apart]).into()
        };
        let mut left = vec![model, sep(), effort, sep(), access];
        if plans {
            // Its word is the first to go where room is short.
            left.extend([sep(), mode_switch(t, &thread.id, thread.plan_mode, width >= access_from + 15.0, room)]);
        }
        // Where the project runs: isolated or not, or on another machine.
        if let Some(p) = project.filter(|p| room == Room::Full || p.isolated || p.remote.is_some()) {
            left.push(sep());
            left.push(match p.remote.as_ref().map(|_| self.location(p)) {
                Some(at) => ui::tip(t, container(icon("link", t.s(mark), t.primary_text)).center(t.s(if folded { 24.0 } else { 28.0 })), format!("Runs on {at}"), None, Position::Top),
                None => if folded { IconBtn::new("shield").small() } else { IconBtn::new("shield") }
                    .ink(if p.isolated { t.primary_text } else { t.muted_foreground })
                    .active(p.isolated)
                    .on(Msg::Isolate(p.id.clone(), !p.isolated))
                    .el(t, if p.isolated { "Isolated: the agent only reaches this project. Click to turn off." } else { "Not isolated. Click to isolate this project." }, None, Position::Top),
            });
        }

        let ready = !typed.text().trim().is_empty() || !files.is_empty() || !quotes.is_empty();
        // `ComposerPrimaryActions.tsx`: send, steer the running turn with what is typed, or stop it.
        let editing = self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread.id);
        let queues = self.settings().follow_up == FollowUp::Queue;
        let what = crate::send::primary(crate::send::Scene { running, ready, editing, held: thread.queue_waits(), queues });
        let on = ready || what.always_on();
        // While a turn runs the button says both ways of sending (`submitTooltip`).
        let says = match crate::send::other(what) {
            _ if !on => String::new(),
            Some(_) => {
                let (this, that) = if queues { ("queue", "steer") } else { ("steer", "queue") };
                let key = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" };
                if breaks { format!("Click to {this}, {key}-click to {that}") } else { format!("Click to {this}, {key}-click or {key}+Enter to {that}") }
            }
            None => what.label().to_owned(),
        };
        let enter = match (breaks, cfg!(target_os = "macos")) {
            (false, _) => "Enter",
            (true, true) => "⌘+Enter",
            (true, false) => "Ctrl+Enter",
        };
        let send = ui::tip(t, crate::send::button(t, what, ready, self.stands_still()), says, (what != crate::send::Primary::Stop && crate::send::other(what).is_none()).then_some(enter), Position::Top);
        let mut right = Row::new().spacing(8).align_y(Alignment::Center);
        if self.settings().snapshots {
            right = right.push(IconBtn::new("camera").on(Msg::Snap(crate::snapshots::SnapMsg::Take(polaris_core::snapshot::Mode::Region))).el(t, "Take a snapshot", None, Position::Top));
        }
        right = right.push(self.voice_button(t, &thread.id));
        if !tight || (asking.is_none() && answer.is_none()) {
            right = right.push(match self.settings().liquid_menu && !self.settings().calm {
                true => crate::plus::plus(t, self.drops_out),
                false => IconBtn::new("paperclip").on(Msg::PickAttachments).el(t, "Attach files", None, Position::Top),
            });
        }
        right = right.extend(self.meters(t, thread));
        // An agent's questions wait (`pendingAction` in `ComposerPrimaryActions.tsx`): the
        // button goes on to the next question or hands the answers in, "Previous" goes back,
        // and the turn can still be stopped.
        match asking {
            Some((ask, q)) => {
                let (at, resting) = (q.draft.at(&ask.questions), self.is_answered(&thread.id, &ask.id));
                // In a narrow composer the buttons are the short ones (`compact`).
                let compact = width < polaris_core::questions::COMPACT_UNDER;
                // Words in the composer answer the question on show, or an option picked for it.
                let answered = !typed.text().trim().is_empty() || q.draft.can_advance(&ask.questions);
                if running {
                    right = right.push(ui::tip(t, crate::send::button(t, crate::send::Primary::Stop, false, self.stands_still()), crate::send::Primary::Stop.label(), None, Position::Top));
                }
                if at > 0 {
                    let back = (!resting).then_some(Msg::Question(QuestionMsg::Previous));
                    right = right.push(match compact {
                        true => ui::tip(t, ui::btn("").icon("chevron-left").on_maybe(back).el(t), "Previous question", None, Position::Top),
                        false => ui::btn("Previous").on_maybe(back).el(t),
                    });
                }
                let label = polaris_core::questions::action_label(at, q.draft.is_last(&ask.questions), resting, compact);
                right = right.push(answer_pill(t, label, (answered && !resting).then_some(Msg::Send), compact));
            }
            None => {
                right = right.push(match answer {
                    Some(crate::send::PlanAnswer::Refine) => pill(t, pill_words(t, "Refine"), Some(Msg::Send), if width < polaris_core::questions::COMPACT_UNDER { 12.0 } else { 16.0 }, 32.0, 999.0.into()),
                    Some(crate::send::PlanAnswer::Implement) => implement_split(t),
                    None => send,
                })
            }
        }
        let left = container(crate::fit::giving(left, 0, 0.0)).width(Length::Fill);

        let mut body = Column::new();
        if !files.is_empty() || !quotes.is_empty() {
            let quotes = quotes.iter().enumerate().map(|(i, q)| crate::citations::chip(t, q, Place::Composer(&thread.id, i, here && self.comment.as_ref().is_some_and(|c| c.is_on(i)))));
            let chips = row(quotes.chain(attachment_chips(t, files, true))).spacing(6).align_y(Alignment::Center).wrap();
            body = body.push(container(chips).padding(Padding { top: 16.0, left: 16.0, right: 16.0, bottom: 0.0 }));
        }
        // The text stands in the same place among the widgets either way: it keeps the focus. A
        // press on the folded one is not for the text, which moves while the composer unfolds. The
        // hint is cut to its one line, where the field's own would go on in another.
        let cover = folded.then(|| {
            let unfold = Msg::Feed(thread.id.clone(), crate::feed::Scrolled::Unfold);
            let line = typed.is_empty().then(|| fit(self.composer_hint(thread), size).font(font).color(hint).line(size * BODY_LINE));
            mouse_area(container(Column::new().push(line)).padding(4).width(Length::Fill).height(Length::Fill)).on_press(unfold).interaction(iced::mouse::Interaction::Text)
        });
        let field = container(stack![editor].push(cover)).width(Length::Fill);
        let mut under = None;
        if folded {
            let field = field.padding(Padding { top: 8.0, right: 8.0, bottom: 8.0, left: 12.0 });
            body = body.push(row![field, container(right).padding(Padding { right: 16.0, ..Padding::ZERO })].align_y(Alignment::Center));
            under = Some(strip_under(t, row![left], 8.0));
        } else {
            body = body.push(row![field.padding(Padding { top: 12.0, right: 12.0, bottom: 4.0, left: 12.0 })]);
            // The user's keywords, where they are turned on (`keywords.rs`).
            if let Some(strip) = self.keyword_strip(t, here) {
                body = body.push(container(strip).padding(Padding { top: 2.0, right: 16.0, bottom: 8.0, left: 16.0 }));
            }
            let controls = row![left, right].align_y(Alignment::Center).height(t.s(32.0));
            body = body.push(container(controls).padding(Padding { top: 0.0, right: 16.0, bottom: 16.0, left: 6.0 }));
        }
        let card_bg = Color { a: t.card.a * 0.8, ..t.card };
        let line = if t.dark { Color { a: 0.05, ..Color::WHITE } } else { t.border };
        let mut card: El<'a> = container(body)
            .padding(1)
            .style(move |_| container::Style {
                background: Some(Background::Color(card_bg)),
                border: Border { color: crate::theme::edge(card_bg, line), width: 1.0, radius: COMPOSER_RADIUS.into() },
                // `shadow-composer dark:shadow-none`: 0 12px 28px -18px at 40 %, which shows as a
                // soft shade under the lower edge and next to nothing at the sides.
                shadow: if t.dark { Shadow::default() } else { Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.16), offset: Vector::new(0.0, 8.0), blur_radius: 16.0 } },
                ..Default::default()
            })
            .into();
        if t.dark {
            card = stack![card, crate::still::still(Sheen(Color { a: 0.031, ..Color::WHITE }, COMPOSER_RADIUS)).height(COMPOSER_RADIUS + 2.0)].into();
        }
        // The border's beam (`ComposerFx.tsx`): the running turn's reasoning level, a quieter
        // preview of it while a message is written, the low-usage flash, or the idle beam.
        let st = self.settings();
        let now = std::time::Instant::now();
        let flash = self.quota_low.flashing(now).filter(|_| here);
        // Somebody's voice comes before all of them.
        let voice = self.voice_sound(&thread.id, here);
        let glow = crate::shot::forced_glow().filter(|_| voice.is_none()).or_else(|| {
            if voice.is_some() {
                return None;
            }
            // What the running turn was asked, or else what is being written.
            let keyword = st.composer_beam && (running || ready) && {
                let asked = thread.messages.iter().rev().filter(|_| running).find_map(|m| match m {
                    Message::User { text, .. } => Some(text.as_str()),
                    _ => None,
                });
                let words = asked.map_or_else(|| std::borrow::Cow::Owned(typed.text()), std::borrow::Cow::Borrowed);
                fx::keyword(thread.provider, thread.level(), &words)
            };
            fx::pick(fx::Scene { calm: self.stands_still(), beam: st.composer_beam, idle_beam: st.idle_beam, flashing: flash.is_some(), running, typing: ready, tier: fx::tier_for(Some(thread.level())), keyword })
        });
        // A flash forced for a screenshot is shown at the moment the beams' clock is stopped at.
        let since = flash.unwrap_or_else(|| now.checked_sub(std::time::Duration::from_secs_f32(crate::shot::beam_at().unwrap_or(0.0))).unwrap_or(now));
        let look = glow.and_then(|g| fx::glow_look(g, t.dark, t.error, since));
        let heat = glow.and_then(|g| if let fx::Glow::Keyword(heat) = g { Some(heat) } else { None });
        // Always mounted, so a beam fades in and out instead of popping, and fire does.
        card = stack![card, crate::beam::beam(look, COMPOSER_RADIUS), crate::flames::flames(heat, t.dark, COMPOSER_RADIUS), crate::voice_glow::glow(voice, t.dark, COMPOSER_RADIUS)].into();
        // The list a typed `@`, `/` or `$` opens stands on this card's top edge.
        card = crate::anim::probe(card, Msg::ComposerAt);

        let mut strips: Vec<El<'a>> = vec![];
        // What sits on the composer's top edge: the messages queued behind the running turn,
        // then what the agent waits for, or else its list of steps; then what it left running;
        // then the usage limit, or that the thread is put away.
        // What came of it while the user was gone stands over all of that.
        if let Some(gone) = self.gone_banner(t, thread) {
            strips.push(gone);
        }
        if let Some(setup) = self.setup_banner(t, thread) {
            strips.push(setup);
        }
        if let Some(queue) = self.queue_banner(t, thread, running) {
            strips.push(queue);
        }
        if let Some(approval) = self.approval_banner(t, thread) {
            strips.push(approval);
        } else if let Some(question) = self.question_banner(t, thread) {
            strips.push(question);
        } else if let Some(plan) = self.plan_banner(t, thread) {
            strips.push(plan);
        } else if let Some(tasks) = self.tasks_banner(t, thread, running, width) {
            strips.push(tasks);
        }
        if let Some(work) = self.work_banner(t, thread) {
            strips.push(work);
        }
        let limited = !running && self.out_of_usage(thread);
        if limited {
            strips.push(self.limit_bar(t, thread, width));
        }
        // One that is out of the way until its limit is reset says both.
        if let Some(banner) = self.put_away_banner(t, thread).filter(|_| !thread.messages.is_empty()).or_else(|| self.resume_banner(t, thread).filter(|_| !limited)) {
            strips.push(banner);
        }
        // Snow lies on whatever is topmost: the first strip, or else the composer itself.
        let bare = strips.is_empty();
        let strips = Column::with_children(strips.into_iter().enumerate().map(|(i, s)| crate::winter::frost(s, 16.0).inset(22.0).ice(0.8).snow(if i == 0 { 7.0 } else { 0.0 }).el()));
        // The prompts put aside have a tab of their own at the right end, beside the strips.
        let pet = perch && self.pet_perches();
        let (mut all, mut aside) = (Column::new(), 0.0);
        if self.stash_shown(&thread.id) {
            let tab = container(crate::winter::frost(self.stash_tab(t, pet && bare, here), 16.0).ice(0.8).el()).padding(Padding { right: 22.0, ..Padding::ZERO });
            // The strips end 22 px before their own right edge: the tab comes 4 px after them.
            all = all.push(row![strips.width(Length::Fill), tab].spacing(-18.0).align_y(Alignment::End));
            if !bare {
                aside = t.s(crate::stash::TAB) + 4.0;
            }
        } else if !bare {
            all = all.push(strips);
        }
        let snow = if bare { 9.0 } else { 0.0 };
        // It lies where it fell when the thread changes, but not on two composers at once.
        let snow_key = if self.split_shown() { key_of(&("composer", &thread.id)) } else { key_of(&"composer") };
        all = all.push(crate::winter::frost(card, COMPOSER_RADIUS).snow(snow).key(snow_key));
        all = all.push(under);
        // Under a new thread's composer: where it will work (`composer-context-strip`).
        if thread.messages.is_empty() && project.is_some_and(|p| !p.computer) {
            all = all.push(self.context_strip(t, thread, project));
        }
        if perch { self.perched(t, thread, turn, all.into(), aside) } else { all.into() }
    }

    /// The strip tucked under a new thread's composer (`composer-context-strip`): where it will
    /// work, and on which branch. Both open a menu.
    pub(super) fn context_strip<'a>(&'a self, t: Tokens, thread: &'a Thread, project: Option<&'a Project>) -> El<'a> {
        let branch = project.and_then(|p| self.git.get(&p.id)).and_then(|g| g.branch.clone());
        let ink = fade(t.muted_foreground, 0.7);
        let chip = |ic: &'static str, label: String, kind: PopupKind| -> El<'a> {
            let open = self.popup.as_ref().is_some_and(|p| p.kind == kind);
            let line = row![icon(ic, t.s(12.0), ink), fit(label, t.s(12.0)).color(ink), icon("chevron-down", t.s(12.0), fade(t.muted_foreground, 0.5))].spacing(4).align_y(Alignment::Center);
            let face = quiet(container(line).center_y(t.s(24.0)).padding([0, 7]), Msg::OpenPopup(kind), t.accent, 8.0).selected(open, t.accent, None);
            crate::anim::probe(face, move |r| Msg::PillAt(kind, r))
        };
        let mut line = row![chip("folder", if thread.worktree.is_some() { "Worktree" } else { "Current checkout" }.into(), PopupKind::Checkout), space::horizontal()].align_y(Alignment::Center);
        if let Some(b) = branch {
            line = line.push(chip("git-branch", ellipsize(&b, 35), PopupKind::Branch));
        }
        strip_under(t, line, 4.0)
    }
}
