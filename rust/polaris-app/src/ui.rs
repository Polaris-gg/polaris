//! The parts every screen is made of: buttons, tooltips, menus, dialogs, settings rows.
//!
//! The sizes are the Electron app's (`apps/web/src/components/ui/button.tsx`: 24, 28 and 32 px
//! controls with 8 px corners and medium labels; `settings/settingsLayout.tsx` for settings rows),
//! so a page put together from these matches the rest of the app without numbers of its own.

use crate::app::Msg;
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::{Tokens, edge, mix_pub};
use crate::uifont::{self, Wrapping, text};
use crate::view::El;
use iced::widget::{Column, button, column, container, mouse_area, opaque, pick_list, row, space, stack, text_editor, text_input, tooltip};
use iced::{Alignment, Background, Border, Color, Length, Padding, Shadow, Vector};
use std::borrow::Cow;

pub use iced::widget::tooltip::Position;

/// The height of buttons, icon buttons and menu rows.
pub const CONTROL: f32 = 28.0;
/// Corners of controls; cards use `CARD_RADIUS`, dialogs `DIALOG_RADIUS`.
pub const RADIUS: f32 = 8.0;
pub const CARD_RADIUS: f32 = 14.0;
pub const DIALOG_RADIUS: f32 = 16.0;
/// Menus and pop-ups: their corners, the space inside their edge, and their rows' corners, which
/// run concentric with them.
pub const MENU_RADIUS: f32 = 14.0;
pub const MENU_PAD: f32 = 5.0;
pub const ROW_RADIUS: f32 = MENU_RADIUS - MENU_PAD;

pub fn fade(c: Color, k: f32) -> Color {
    Color { a: c.a * k, ..c }
}

fn no_shadow() -> Shadow {
    Shadow::default()
}

/// The soft shadow under a raised control in light mode (dark ones are told apart by their edge).
fn lift(t: Tokens) -> Shadow {
    if t.dark { no_shadow() } else { Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.06), offset: Vector::new(0.0, 1.0), blur_radius: 2.0 } }
}

/// The shadow of menus and pop-ups.
pub fn float_shadow(t: Tokens) -> Shadow {
    Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, if t.dark { 0.55 } else { 0.16 }), offset: Vector::new(0.0, 10.0), blur_radius: 30.0 }
}

/// Where menus, pickers and tooltips sit.
pub fn popover(t: Tokens, radius: f32) -> impl Fn(&iced::Theme) -> container::Style + Copy {
    move |_| container::Style {
        background: Some(Background::Color(t.popover)),
        border: Border { color: edge(t.popover, if t.dark { Color { a: 0.1, ..Color::WHITE } } else { t.border }), width: 1.0, radius: radius.into() },
        shadow: float_shadow(t),
        text_color: Some(t.foreground),
        ..Default::default()
    }
}

// ----------------------------------------------------------------------- Buttons

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// The one thing a place is for.
    Primary,
    /// Any other action on a page.
    Outline,
    /// Only a label until the pointer is over it.
    Ghost,
    /// Deletes or discards.
    Danger,
}

/// A button with a label. Build it with [`btn`], finish it with [`Btn::el`].
pub struct Btn<'a> {
    label: Cow<'a, str>,
    lead: Option<&'static str>,
    mark: Option<El<'a>>,
    trail: Option<&'static str>,
    look: Look,
    height: f32,
    width: Length,
    on: Option<Msg>,
    /// The label's color when it differs from the look's.
    ink: Option<Color>,
    /// A wide button's label starts at its left edge.
    start: bool,
}

/// An outlined button, 28 px high, that does nothing until it gets [`Btn::on`].
pub fn btn<'a>(label: impl Into<Cow<'a, str>>) -> Btn<'a> {
    Btn { label: label.into(), lead: None, mark: None, trail: None, look: Look::Outline, height: CONTROL, width: Length::Shrink, on: None, ink: None, start: false }
}

impl<'a> Btn<'a> {
    pub fn on(mut self, msg: Msg) -> Self {
        self.on = Some(msg);
        self
    }

    /// Without a message the button is shown disabled.
    pub fn on_maybe(mut self, msg: Option<Msg>) -> Self {
        self.on = msg;
        self
    }

    pub fn icon(mut self, name: &'static str) -> Self {
        self.lead = Some(name);
        self
    }

    /// A logo or bot in front of the label.
    pub fn mark(mut self, mark: El<'a>) -> Self {
        self.mark = Some(mark);
        self
    }

    /// An icon behind the label ("chevron-down" for something that opens).
    pub fn trail(mut self, name: &'static str) -> Self {
        self.trail = Some(name);
        self
    }

    pub fn look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }

    pub fn primary(self) -> Self {
        self.look(Look::Primary)
    }

    pub fn ghost(self) -> Self {
        self.look(Look::Ghost)
    }

    pub fn danger(self) -> Self {
        self.look(Look::Danger)
    }

    /// 24 px, for rows and headers of lists.
    pub fn small(mut self) -> Self {
        self.height = 24.0;
        self
    }

    /// 32 px, for the main action of a page or dialog.
    pub fn large(mut self) -> Self {
        self.height = 32.0;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    pub fn ink(mut self, color: Color) -> Self {
        self.ink = Some(color);
        self
    }

    /// In a button wider than its label, the label starts at the left (`justify-start`).
    pub fn start(mut self) -> Self {
        self.start = true;
        self
    }

    pub fn el(self, t: Tokens) -> El<'a> {
        // `xs`, `sm` and the default size of the Electron app's button.
        let (size, glyph, pad, gap, radius) = match self.height {
            h if h <= 24.0 => (12.0, 14.0, 8.0, 4.0, RADIUS),
            h if h < 32.0 => (14.0, 16.0, 10.0, 6.0, RADIUS),
            _ => (14.0, 16.0, 12.0, 8.0, RADIUS),
        };
        let red = Color::from_rgb8(0xdc, 0x26, 0x26);
        let (bg, line, ink, hover) = match self.look {
            Look::Primary => (t.primary, Some(mix_pub(t.primary, Color::WHITE, 0.14)), t.primary_foreground, Color { a: 0.12, ..Color::WHITE }),
            Look::Outline => (if t.dark { Color { a: 0.035, ..Color::WHITE } } else { t.card }, Some(t.input), t.foreground, t.accent),
            Look::Ghost => (Color::TRANSPARENT, None, fade(t.foreground, 0.82), t.accent),
            Look::Danger => (red, Some(mix_pub(red, Color::WHITE, 0.16)), Color::WHITE, Color { a: 0.12, ..Color::WHITE }),
        };
        // A button that is only an icon is a square (`icon-xs`, `icon-sm`).
        let pad = if self.label.is_empty() && self.lead.is_some() && self.mark.is_none() && self.trail.is_none() { (t.s(self.height) - t.s(glyph)) / 2.0 } else { pad };
        let on = self.on.is_some();
        let k = if on { 1.0 } else { 0.5 };
        let ink = fade(self.ink.unwrap_or(ink), k);
        let mut line_of = row![].spacing(gap).align_y(Alignment::Center);
        if let Some(name) = self.lead {
            let color = if self.look == Look::Outline || self.look == Look::Ghost { fade(ink, 0.8) } else { ink };
            line_of = line_of.push(icon(name, t.s(glyph), color));
        }
        if let Some(mark) = self.mark {
            line_of = line_of.push(mark);
        }
        if !self.label.is_empty() {
            line_of = line_of.push(fit(self.label, t.s(size)).font(uifont::medium()).color(ink));
        }
        if let Some(name) = self.trail {
            line_of = line_of.push(icon(name, t.s(glyph - 2.0), fade(ink, 0.7)));
        }
        let height = t.s(self.height);
        let mut body = container(line_of).center_y(height).padding([0.0, pad]).width(self.width);
        if self.width != Length::Shrink && !self.start {
            body = body.align_x(Alignment::Center);
        }
        let pressed = Color { a: 0.14, ..Color::BLACK };
        let face = button(body).padding(0).width(self.width).on_press_maybe(self.on).style(move |_, status| button::Style {
            background: (status == button::Status::Pressed).then_some(Background::Color(pressed)),
            text_color: ink,
            border: Border { radius: radius.into(), ..Default::default() },
            snap: false,
            ..button::Style::default()
        });
        let shadow = if self.look == Look::Ghost { no_shadow() } else { lift(t) };
        let mut face = crate::anim::hover(face, if on { hover } else { Color::TRANSPARENT }, radius);
        if self.look != Look::Ghost {
            face = face.base(fade(bg, k), line.map(|c| fade(c, k)), shadow);
        }
        crate::winter::frost(face, radius).ice(if self.look == Look::Ghost { 0.0 } else { 0.8 * k }).el()
    }
}

/// A square button with only an icon, explained by a tooltip under it.
pub fn icon_btn<'a>(t: Tokens, name: &str, hint: impl Into<Cow<'a, str>>, on: impl Into<Option<Msg>>) -> El<'a> {
    IconBtn::new(name).on(on).el(t, hint, None, Position::Bottom)
}

/// [`icon_btn`] at 24 px, for rows and card headers.
pub fn icon_btn_small<'a>(t: Tokens, name: &str, hint: impl Into<Cow<'a, str>>, on: impl Into<Option<Msg>>) -> El<'a> {
    IconBtn::new(name).small().on(on).el(t, hint, None, Position::Top)
}

/// An icon button with more say: whether it is on, its color, its shortcut and side of the hint.
pub struct IconBtn {
    name: String,
    size: f32,
    glyph: f32,
    active: bool,
    ink: Option<Color>,
    on: Option<Msg>,
    note: Option<String>,
}

impl IconBtn {
    pub fn new(name: &str) -> Self {
        Self { name: name.to_owned(), size: CONTROL, glyph: 16.0, active: false, ink: None, on: None, note: None }
    }

    pub fn small(mut self) -> Self {
        (self.size, self.glyph) = (24.0, 14.0);
        self
    }

    pub fn on(mut self, msg: impl Into<Option<Msg>>) -> Self {
        self.on = msg.into();
        self
    }

    /// Shown pressed: what it opens is open.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn ink(mut self, color: Color) -> Self {
        self.ink = Some(color);
        self
    }

    /// A quieter second line of the hint: what else the button does.
    pub fn note(mut self, note: Option<String>) -> Self {
        self.note = note;
        self
    }

    pub fn el<'a>(self, t: Tokens, hint: impl Into<Cow<'a, str>>, keys: Option<&'static str>, at: Position) -> El<'a> {
        let size = t.s(self.size);
        let radius = RADIUS;
        let ink = self.ink.unwrap_or(if self.active { t.foreground } else { t.muted_foreground });
        let ink = if self.on.is_some() { ink } else { fade(ink, 0.45) };
        let face = button(container(icon(&self.name, t.s(self.glyph), ink)).center(size)).padding(0).on_press_maybe(self.on.clone()).style(move |_, _| button::Style {
            border: Border { radius: radius.into(), ..Default::default() },
            snap: false,
            ..button::Style::default()
        });
        let hover = if self.on.is_some() { t.accent } else { Color::TRANSPARENT };
        let face = crate::anim::hover(face, hover, radius).selected(self.active, if t.dark { Color { a: 0.1, ..t.foreground } } else { Color { a: 0.07, ..t.foreground } }, None);
        tip_noted(t, face, hint, keys, self.note, at)
    }
}

// ---------------------------------------------------------------------- Tooltips

/// Explains `content` while the pointer rests on it.
pub fn tip<'a>(t: Tokens, content: impl Into<El<'a>>, hint: impl Into<Cow<'a, str>>, keys: Option<&'static str>, at: Position) -> El<'a> {
    tip_noted(t, content, hint, keys, None, at)
}

/// [`tip`] with a quieter second line.
pub(crate) fn tip_noted<'a>(t: Tokens, content: impl Into<El<'a>>, hint: impl Into<Cow<'a, str>>, keys: Option<&'static str>, note: Option<String>, at: Position) -> El<'a> {
    let hint = hint.into();
    if hint.is_empty() {
        return content.into();
    }
    let mut line = row![text(hint).size(t.s(12.0)).color(t.foreground)].spacing(8).align_y(Alignment::Center);
    if let Some(k) = keys {
        line = line.push(kbd(t, k));
    }
    let words: El<'a> = match note {
        Some(note) => iced::widget::column![line, text(note).size(t.s(12.0)).color(t.muted_foreground)].spacing(2).into(),
        None => line.into(),
    };
    tip_of(t, content, words, 320.0, at)
}

/// [`tip`] with more to say than a line.
pub(crate) fn tip_of<'a>(t: Tokens, content: impl Into<El<'a>>, face: El<'a>, width: f32, at: Position) -> El<'a> {
    tooltip(content, bubble(t, face, width), at).gap(5).padding(0).delay(crate::chips::REST).into()
}

/// What the words of a tip stand on, `width` at the most.
pub(crate) fn bubble<'a>(t: Tokens, words: El<'a>, width: f32) -> El<'a> {
    let shadow = Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.25), offset: Vector::new(0.0, 4.0), blur_radius: 12.0 };
    container(words).padding([4, 8]).max_width(t.s(width)).style(move |_| container::Style { shadow, ..popover(t, 6.0)(&iced::Theme::Dark) }).into()
}

/// A keyboard shortcut.
pub fn kbd<'a>(t: Tokens, keys: impl Into<Cow<'a, str>>) -> El<'a> {
    container(text(keys.into()).size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground).wrapping(Wrapping::None))
        .center_y(t.s(20.0))
        .padding([0, 4])
        .style(move |_| container::Style { background: Some(Background::Color(t.muted)), border: Border { radius: 4.0.into(), ..Default::default() }, ..Default::default() })
        .into()
}

/// A small word on a tint of its color ("Draft", "Merged", "Recommended").
pub fn badge<'a>(t: Tokens, label: impl Into<Cow<'a, str>>, color: Color) -> El<'a> {
    container(text(label.into()).size(t.s(11.0)).font(uifont::medium()).color(color).wrapping(Wrapping::None))
        .center_y(t.s(18.0))
        .padding([0, 6])
        .style(move |_| container::Style { background: Some(Background::Color(Color { a: if t.dark { 0.14 } else { 0.1 }, ..color })), border: Border { radius: 4.0.into(), ..Default::default() }, ..Default::default() })
        .into()
}

// ------------------------------------------------------------------------- Menus

/// A menu's surface around its rows.
/// Its rows touch, 28 px apart as the Electron app's (`ui/menu.tsx`), and the arrow keys walk them.
pub fn menu<'a>(t: Tokens, width: f32, rows: impl IntoIterator<Item = El<'a>>) -> El<'a> {
    let list = container(Column::with_children(rows).width(Length::Fill)).padding(MENU_PAD).width(t.s(width)).style(popover(t, MENU_RADIUS));
    crate::anim::keys(crate::view::solid(crate::winter::frost(list, MENU_RADIUS)))
}

/// A menu at a point of the window, kept inside it, over a layer that closes it on a click
/// elsewhere. It is there at once, as the Electron app's menus are.
pub fn floating<'a>(_t: Tokens, window: iced::Size, menu: El<'a>, at: iced::Point, size: iced::Size, close: Msg) -> El<'a> {
    let (left, top) = place_in(window, at, size);
    let placed = container(menu).padding(Padding { top, left, right: 0.0, bottom: 0.0 });
    stack![around(close), placed].into()
}

/// What lies around a menu: a click there closes it. Nothing under it hears of the pointer
/// meanwhile: no row lights up, and the button that opened the menu keeps no tip.
pub fn around<'a>(close: Msg) -> El<'a> {
    opaque(mouse_area(space().width(Length::Fill).height(Length::Fill)).on_press(close.clone()).on_right_press(close))
}

/// The same around a dialog, which only a left click beside it closes.
pub fn behind<'a>(close: Msg) -> El<'a> {
    opaque(mouse_area(space().width(Length::Fill).height(Length::Fill)).on_press(close))
}

/// A question that stays until it is answered (`AlertDialog`): what it says, and its buttons on a
/// tint under it.
pub fn alert<'a>(t: Tokens, window: iced::Size, head: impl Into<El<'a>>, buttons: impl Into<El<'a>>) -> El<'a> {
    let head = container(head).padding(24).width(Length::Fill);
    // The foot's tint ends in the dialog's own corners (`AlertDialogFooter`).
    let tint = Color { a: 0.72 * t.muted.a, ..t.muted };
    let foot = container(row![space::horizontal(), buttons.into()]).padding([16, 24]).width(Length::Fill).style(move |_| container::Style {
        background: Some(Background::Color(tint)),
        border: Border { radius: iced::border::bottom(DIALOG_RADIUS - 1.0), ..Default::default() },
        ..Default::default()
    });
    // `max-w-lg`
    let width = t.s(512.0).min(window.width - 32.0).max(280.0);
    let card = container(column![head, line(t), foot].width(Length::Fill)).padding(1).width(width).style(dialog_style(t));
    // A click beside it does nothing.
    stack![behind(Msg::Nothing), container(crate::anim::reveal(crate::view::solid(card), t.card, DIALOG_RADIUS).pop()).center(Length::Fill)].into()
}

/// Where a box of `size` opened at `at` goes so that it stays inside the window, 8 px from its edges.
pub fn place_in(window: iced::Size, at: iced::Point, size: iced::Size) -> (f32, f32) {
    let within = |at: f32, size: f32, room: f32| at.min(room - size - 8.0).max(8.0);
    (within(at.x, size.width, window.width), within(at.y, size.height, window.height))
}

/// One row of a menu.
pub struct Item<'a> {
    label: Cow<'a, str>,
    note: Option<Cow<'a, str>>,
    lead: Option<El<'a>>,
    icon: Option<&'a str>,
    trail: Option<El<'a>>,
    danger: bool,
    selected: bool,
    on: Option<Msg>,
}

pub fn item<'a>(label: impl Into<Cow<'a, str>>) -> Item<'a> {
    Item { label: label.into(), note: None, lead: None, icon: None, trail: None, danger: false, selected: false, on: None }
}

impl<'a> Item<'a> {
    pub fn on(mut self, msg: impl Into<Option<Msg>>) -> Self {
        self.on = msg.into();
        self
    }

    pub fn icon(mut self, name: &'a str) -> Self {
        self.icon = Some(name);
        self
    }

    /// A logo, bot or check box in front.
    pub fn lead(mut self, lead: impl Into<El<'a>>) -> Self {
        self.lead = Some(lead.into());
        self
    }

    /// Something quiet at the end: a shortcut, a count, a time.
    pub fn hint(mut self, t: Tokens, hint: impl Into<Cow<'a, str>>) -> Self {
        self.trail = Some(text(hint.into()).size(t.s(12.0)).color(t.muted_foreground).wrapping(Wrapping::None).into());
        self
    }

    pub fn trail(mut self, trail: impl Into<El<'a>>) -> Self {
        self.trail = Some(trail.into());
        self
    }

    /// A second line that explains the choice.
    pub fn note(mut self, note: impl Into<Cow<'a, str>>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn el(self, t: Tokens) -> El<'a> {
        let k = if self.on.is_some() { 1.0 } else { 0.5 };
        let ink = fade(if self.danger { t.error } else { t.foreground }, k);
        // An icon is 16 px at 80 % and sits 2 px nearer the edge and its label than anything else
        // in a row does (the web's `-mx-0.5`).
        let near = if self.icon.is_some() { 6.0 } else { 8.0 };
        let mut line = row![].spacing(near).align_y(Alignment::Center).width(Length::Fill);
        if let Some(name) = self.icon {
            line = line.push(icon(name, t.s(16.0), if self.danger { ink } else { fade(t.muted_foreground, 0.8 * k) }));
        }
        if let Some(lead) = self.lead {
            line = line.push(lead);
        }
        let two = self.note.is_some();
        let label = fit(self.label, t.s(14.0)).font(if two { uifont::medium() } else { uifont::current() }).color(ink).width(Length::Fill);
        line = match self.note {
            Some(note) => line.push(column![label, text(note).size(t.s(12.0)).color(fade(t.muted_foreground, k))].spacing(2).width(Length::Fill)),
            None => line.push(label),
        };
        if let Some(trail) = self.trail {
            line = line.push(trail);
        }
        let sides = |v: f32| Padding { top: v, bottom: v, left: near, right: 8.0 };
        let body = if two { container(line).padding(sides(6.0)) } else { container(line).center_y(t.s(CONTROL)).padding(sides(0.0)) };
        // The lit row is the accent whatever it does: a dangerous one differs by its red words.
        let hover = if self.on.is_none() { Color::TRANSPARENT } else { t.accent };
        let runs = self.on.clone();
        let face = button(body.width(Length::Fill)).padding(0).width(Length::Fill).on_press_maybe(self.on).style(|_, _| button::Style::default());
        crate::anim::hover(face, hover, ROW_RADIUS).selected(self.selected, fade(t.foreground, 0.08), None).runs(runs).into()
    }
}

/// The line between parts of a menu (the web's `mx-2 my-1 h-px`).
pub fn menu_rule<'a>(t: Tokens) -> El<'a> {
    container(line(t)).padding(Padding { top: 4.0, bottom: 4.0, left: 8.0, right: 8.0 }).into()
}

/// The quiet name of a part of a menu (the web's `px-2 py-1.5 text-xs font-medium`).
pub fn menu_label<'a>(t: Tokens, label: impl Into<Cow<'a, str>>) -> El<'a> {
    container(fit(label, t.s(12.0)).font(uifont::medium()).color(t.muted_foreground)).padding([6, 8]).into()
}

/// A hairline over the full width.
pub fn line<'a>(t: Tokens) -> El<'a> {
    rule_of(t.border)
}

pub fn rule_of<'a>(color: Color) -> El<'a> {
    container(space().width(Length::Fill).height(1)).style(move |_| container::Style { background: Some(Background::Color(color)), ..Default::default() }).into()
}

// ----------------------------------------------------------------- Cards and rows

/// A card's surface.
pub fn card_style(t: Tokens, radius: f32) -> impl Fn(&iced::Theme) -> container::Style + Copy {
    let bg = fade(t.card, 0.4);
    move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border { color: edge(bg, fade(t.border, 0.6)), width: 1.0, radius: radius.into() },
        ..Default::default()
    }
}

/// A dashboard tile's surface (`surface-glass` with `border-border/70`).
pub fn tile_style(t: Tokens, radius: f32) -> impl Fn(&iced::Theme) -> container::Style + Copy {
    move |_| container::Style { border: Border { color: edge(t.background, fade(t.border, 0.7)), width: 1.0, radius: radius.into() }, ..Default::default() }
}

pub fn card<'a>(t: Tokens, content: impl Into<El<'a>>) -> El<'a> {
    crate::winter::frost(container(content).width(Length::Fill).style(card_style(t, CARD_RADIUS)), CARD_RADIUS).snow(7.0).el()
}

/// Rows in one card, told apart by hairlines.
pub fn rows<'a>(t: Tokens, rows: impl IntoIterator<Item = El<'a>>) -> El<'a> {
    let mut list = Column::new().width(Length::Fill);
    for (i, r) in rows.into_iter().enumerate() {
        if i > 0 {
            list = list.push(rule_of(fade(t.border, 0.5)));
        }
        list = list.push(r);
    }
    // One pixel in, so the hairlines do not cross the card's edge.
    card(t, container(list).padding(1))
}

/// The names under which the search of the settings finds a row and a part of a page (`anim::Seek`).
pub fn row_id(title: &str) -> iced::widget::Id {
    format!("setting:{title}").into()
}

pub fn group_id(title: &str) -> iced::widget::Id {
    format!("settings:{title}").into()
}

/// A settings row: what it is, what it does, and its control at the right.
pub fn setting<'a>(t: Tokens, title: impl Into<Cow<'a, str>>, note: impl Into<Cow<'a, str>>, control: impl Into<El<'a>>) -> El<'a> {
    let (title, note) = (title.into(), note.into());
    let id = row_id(&title);
    let mut words = column![container(text(title).size(t.s(14.0)).font(uifont::medium()).color(t.foreground)).center_y(t.s(20.0))].spacing(4).width(Length::Fill);
    if !note.is_empty() {
        words = words.push(container(text(note).size(t.s(12.0)).line_height(1.5).color(fade(t.muted_foreground, 0.8))).max_width(t.s(576.0)));
    }
    container(row![words, control.into()].spacing(32).align_y(Alignment::Center)).padding([12, 16]).width(Length::Fill).id(id).into()
}

/// A part of a settings page: its name, something at the right, and what belongs to it.
pub fn group<'a>(t: Tokens, title: impl Into<Cow<'a, str>>, side: Option<El<'a>>, body: impl Into<El<'a>>) -> El<'a> {
    let title = title.into();
    let id = group_id(&title);
    let mut head = row![fit(title, t.s(14.0)).color(fade(t.foreground, 0.7)).width(Length::Fill)].spacing(6).align_y(Alignment::Center).height(t.s(CONTROL));
    if let Some(side) = side {
        head = head.push(side);
    }
    column![container(head).padding(Padding { left: 16.0, right: 16.0, ..Padding::ZERO }).id(id), body.into()].spacing(10).width(Length::Fill).into()
}

/// What a page or list shows while it has nothing.
pub fn empty<'a>(t: Tokens, name: &str, title: impl Into<Cow<'a, str>>, note: impl Into<Cow<'a, str>>, action: Option<El<'a>>) -> El<'a> {
    let mark = container(icon(name, t.s(18.0), t.muted_foreground)).center(t.s(40.0)).style(card_style(t, 10.0));
    let words = column![
        text(title.into()).size(t.s(15.0)).font(uifont::semibold()).color(t.foreground),
        text(note.into()).size(t.s(13.0)).line_height(1.45).color(t.muted_foreground).align_x(Alignment::Center),
    ]
    .spacing(5)
    .align_x(Alignment::Center);
    let mut all = column![mark, words].spacing(14).align_x(Alignment::Center).max_width(t.s(380.0));
    if let Some(action) = action {
        all = all.push(action);
    }
    container(all).center_x(Length::Fill).padding([40, 20]).into()
}

// ---------------------------------------------------------------------- Controls

pub fn toggle<'a>(t: Tokens, on: bool, msg: impl Fn(bool) -> Msg + 'static) -> El<'a> {
    // The web's switch: `bg-input` while off, and a thumb in the page's color.
    crate::anim::switch(on, msg, t.primary, t.input, t.background).into()
}

/// One of a few choices, side by side (the web's segmented `ToggleGroup`, `ui/toggle-group.tsx`):
/// a 28 px strip of 24 px choices. Each is a label, or an icon with a hint; a choice without a
/// message is switched off.
pub fn segments<'a>(t: Tokens, choices: impl IntoIterator<Item = (Cow<'a, str>, Option<&'static str>, bool, Option<Msg>)>) -> El<'a> {
    // Lit: `bg-input/72` in the dark, the page's color with an edge in the light.
    let (lit, ring, over) = if t.dark { (fade(t.input, 0.72), None, fade(t.input, 0.32)) } else { (t.background, Some(fade(t.border, 0.6)), fade(t.background, 0.55)) };
    let mut bar = row![].spacing(2);
    for (label, name, active, msg) in choices {
        let off = msg.is_none();
        let dim = |c: Color| if off { fade(c, 0.64) } else { c };
        let ink = dim(if active { t.foreground } else { t.muted_foreground });
        let face: El<'a> = match name {
            Some(name) => container(icon(name, t.s(14.0), ink)).center_x(t.s(30.0)).center_y(t.s(24.0)).into(),
            None => container(fit(label.clone(), t.s(14.0)).font(uifont::medium()).color(ink)).center_y(t.s(24.0)).padding([0, 11]).into(),
        };
        let face = button(face).padding(0).on_press_maybe(msg).style(|_, _| button::Style::default());
        let face = crate::anim::hover(face, if active || off { Color::TRANSPARENT } else { over }, 8.0).selected(active, dim(lit), ring);
        bar = bar.push(if name.is_some() { tip(t, face, label, None, Position::Top) } else { face.into() });
    }
    let bg = fade(t.input, 0.4);
    container(bar).padding(2).style(move |_| container::Style { background: Some(Background::Color(bg)), border: Border { radius: 10.0.into(), ..Default::default() }, ..Default::default() }).into()
}

/// A drop-down for one of several values.
pub fn select<'a, T, L, V>(t: Tokens, options: L, selected: Option<V>, on: impl Fn(T) -> Msg + 'a) -> pick_list::PickList<'a, T, L, V, Msg>
where
    T: ToString + PartialEq + Clone + 'a,
    L: std::borrow::Borrow<[T]> + 'a,
    V: std::borrow::Borrow<T> + 'a,
{
    let bg = if t.dark { Color { a: 0.035, ..Color::WHITE } } else { t.card };
    pick_list(options, selected, on)
        .font(uifont::current())
        .text_size(t.s(13.0))
        .padding([5, 10])
        .handle(pick_list::Handle::Arrow { size: Some(iced::Pixels(t.s(9.0))) })
        .style(move |_, status| {
            let over = matches!(status, pick_list::Status::Hovered | pick_list::Status::Opened { .. });
            let bg = if over { if t.dark { Color { a: 0.07, ..Color::WHITE } } else { t.accent } } else { bg };
            pick_list::Style {
                text_color: t.foreground,
                placeholder_color: t.muted_foreground,
                handle_color: t.muted_foreground,
                background: Background::Color(bg),
                border: Border { color: edge(bg, t.input), width: 1.0, radius: RADIUS.into() },
            }
        })
        .menu_style(move |_| iced::overlay::menu::Style {
            background: Background::Color(t.popover),
            border: Border { color: edge(t.popover, if t.dark { Color { a: 0.1, ..Color::WHITE } } else { t.border }), width: 1.0, radius: RADIUS.into() },
            text_color: t.foreground,
            selected_text_color: t.foreground,
            selected_background: Background::Color(t.accent),
            shadow: float_shadow(t),
        })
}

/// A text field of several lines.
pub fn editor_style(t: Tokens, status: text_editor::Status) -> text_editor::Style {
    let lit = matches!(status, text_editor::Status::Focused { .. });
    let bg = if t.dark { Color { a: 0.035, ..Color::WHITE } } else { t.card };
    text_editor::Style {
        background: Background::Color(bg),
        border: Border { color: edge(bg, if lit { fade(t.primary_text, 0.75) } else { t.input }), width: 1.0, radius: RADIUS.into() },
        placeholder: fade(t.muted_foreground, 0.8),
        value: t.foreground,
        selection: t.primary_subtle,
    }
}

/// The box of a choice (`ui/checkbox.tsx`): picked, not picked, or some of several (`None`).
pub fn tick<'a>(t: Tokens, picked: Option<bool>) -> El<'a> {
    let glyph = match picked {
        Some(true) => Some(("check", t.primary_foreground)),
        Some(false) => None,
        None => Some(("minus", t.foreground)),
    };
    let face: El<'a> = glyph.map_or_else(|| space().into(), |(name, ink)| icon(name, t.s(12.0), ink).into());
    let bg = if picked == Some(true) { t.primary } else if t.dark { Color { a: 0.32 * t.input.a, ..t.input } } else { t.background };
    let line = if picked == Some(true) { t.primary } else { edge(bg, t.input) };
    container(face).center(t.s(16.0)).style(move |_| crate::view::surface(bg, line, 4.0)).into()
}

/// A one-line text field.
pub fn field_style(t: Tokens, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused { .. });
    let bg = if t.dark { Color { a: 0.035, ..Color::WHITE } } else { t.card };
    text_input::Style {
        background: Background::Color(bg),
        border: Border { color: edge(bg, if focused { fade(t.primary_text, 0.75) } else { t.input }), width: 1.0, radius: RADIUS.into() },
        icon: t.muted_foreground,
        placeholder: fade(t.muted_foreground, 0.8),
        value: t.foreground,
        selection: t.primary_subtle,
    }
}

/// A field without a box of its own (the search rows of menus and lists).
pub fn bare_style(t: Tokens, _: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: t.muted_foreground,
        placeholder: fade(t.muted_foreground, 0.8),
        value: t.foreground,
        selection: t.primary_subtle,
    }
}

// ----------------------------------------------------------------------- Dialogs

/// A dialog: title, an optional line under it, its body, and buttons at the bottom right.
pub fn dialog<'a>(t: Tokens, width: f32, title: impl Into<Cow<'a, str>>, note: impl Into<Cow<'a, str>>, body: Option<El<'a>>, buttons: Vec<El<'a>>) -> El<'a> {
    let note = note.into();
    let mut head = column![text(title.into()).size(t.s(17.0)).font(uifont::semibold()).color(t.foreground)].spacing(6);
    if !note.is_empty() {
        head = head.push(text(note).size(t.s(13.0)).line_height(1.45).color(t.muted_foreground));
    }
    let mut all = column![head].spacing(18).width(Length::Fill);
    if let Some(body) = body {
        all = all.push(body);
    }
    if !buttons.is_empty() {
        all = all.push(row![space().width(Length::Fill), iced::widget::Row::with_children(buttons).spacing(8)]);
    }
    crate::view::solid(crate::winter::frost(container(all).padding(20).width(t.s(width)).style(dialog_style(t)), DIALOG_RADIUS))
}

pub fn dialog_style(t: Tokens) -> impl Fn(&iced::Theme) -> container::Style + Copy {
    let bg = if t.dark { Color { a: t.popover.a, ..mix_pub(t.background, t.popover, 0.6) } } else { Color { a: t.popover.a, ..t.card } };
    move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border { color: edge(bg, if t.dark { Color { a: 0.1, ..Color::WHITE } } else { t.border }), width: 1.0, radius: DIALOG_RADIUS.into() },
        shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, if t.dark { 0.7 } else { 0.22 }), offset: Vector::new(0.0, 20.0), blur_radius: 60.0 },
        text_color: Some(t.foreground),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_without_a_message_is_disabled() {
        assert!(btn("Save").on.is_none());
        assert!(btn("Save").on(Msg::Nothing).on.is_some());
        assert!(btn("Save").on(Msg::Nothing).on_maybe(None).on.is_none());
    }

    #[test]
    fn sizes_step_by_four() {
        assert_eq!([btn("a").small().height, btn("a").height, btn("a").large().height], [24.0, CONTROL, 32.0]);
        assert_eq!(CARD_RADIUS, 14.0);
    }

    #[test]
    fn fading_scales_what_is_already_translucent() {
        assert_eq!(fade(Color { a: 0.5, ..Color::WHITE }, 0.5).a, 0.25);
    }

    #[test]
    fn a_menu_stays_inside_the_window() {
        let (window, size) = (iced::Size::new(800.0, 600.0), iced::Size::new(200.0, 300.0));
        assert_eq!(place_in(window, iced::Point::new(100.0, 50.0), size), (100.0, 50.0));
        // Opened near the lower right corner, it moves up and left to fit.
        assert_eq!(place_in(window, iced::Point::new(790.0, 590.0), size), (592.0, 292.0));
        // A window smaller than the menu keeps its top left corner in sight.
        assert_eq!(place_in(iced::Size::new(150.0, 100.0), iced::Point::new(40.0, 40.0), size), (8.0, 8.0));
    }
}
