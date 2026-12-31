//! How a tab with a web page looks (`PreviewChromeRow.tsx`, `PreviewMoreMenu.tsx`,
//! `BrowserDeviceToolbar.tsx`, `PreviewEmptyState.tsx` and `PreviewUnreachable.tsx` in the Electron
//! app): the address with its buttons on top, and under them the page, or what there is to say
//! when there is none. The tabs themselves are in `browser_tab.rs`.

use crate::anim;
use crate::app::*;
use crate::browser_tab::{ANSWER_ID, DEVICES, Deed, Device, Sign, Tab, Trouble, WebMsg, ZOOM_SAID, address_id, tools};
use crate::chat::quiet;
use crate::fields;
use crate::fit::fit;
use crate::icons::{self, icon};
use crate::page_view::PageView;
use crate::theme::Tokens;
use crate::ui::{self, IconBtn, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse};
use iced::widget::{Column, Row, column, container, mouse_area, opaque, row, space, stack, text_input};
use iced::{Alignment, Color, Element, Event, Length, Padding, Rectangle, Shadow, Size, Vector, window};
use polaris_core::browser::{self, Asks, Look, Question, Visit};
use polaris_core::ports::Site;
use std::time::{Duration, Instant};

/// The row with the address, and the one with the size of a device.
pub const BAR: f32 = 40.0;
pub const DEVICE_BAR: f32 = 32.0;
/// So many of the recent pages are listed.
const RECENT: usize = 8;
/// How tall a tab is as one of several under each other.
const CARD: f32 = 480.0;
/// The widest a list or a message of a tab gets (`max-w-xl`).
const COLUMN: f32 = 576.0;
/// The width of the page's menu, and of that of the devices.
pub const MENU_W: f32 = 224.0;
pub const DEVICES_W: f32 = 264.0;
/// The line while a page loads: how long it takes to its end, and to go (`preview-loading-progress`).
const FILLS: f32 = 5.3;
const GOES: f32 = 0.37;

/// What the browser says of a page that it could not load (`errorCodeMessages.ts`).
fn reason(code: &str) -> &'static str {
    match code {
        "ERR_NAME_NOT_RESOLVED" | "ERR_NAME_RESOLUTION_FAILED" => "DNS address could not be found",
        "ERR_CONNECTION_REFUSED" => "Connection refused",
        "ERR_CONNECTION_RESET" => "Connection was reset",
        "ERR_CONNECTION_CLOSED" => "Connection was closed",
        "ERR_CONNECTION_TIMED_OUT" | "ERR_TIMED_OUT" => "Connection timed out",
        "ERR_INTERNET_DISCONNECTED" => "No internet connection",
        "ERR_CERT_AUTHORITY_INVALID" => "Certificate authority is not trusted",
        "ERR_CERT_COMMON_NAME_INVALID" => "Certificate hostname mismatch",
        "ERR_CERT_DATE_INVALID" => "Certificate is expired or not yet valid",
        "ERR_TOO_MANY_REDIRECTS" => "Too many redirects",
        "ERR_UNSAFE_PORT" => "Browsers do not open pages on this port",
        "ERR_INVALID_URL" => "This is not an address",
        "ERR_PAGE_CRASHED" => "The page crashed",
        _ => "The page could not be loaded",
    }
}

fn act(tab: &Tab, deed: Deed) -> Msg {
    Msg::Web(WebMsg::Do(tab.id, deed))
}

/// Takes a picture of the page, or records it.
fn camera(t: Tokens, tab: &Tab, there: bool) -> El<'_> {
    let face = IconBtn::new("camera").small().active(tab.filmed).on((there || tab.filmed).then(|| act(tab, Deed::Shoot)));
    if !tab.filmed {
        return face.el(t, "Screenshot \u{b7} Shift-click to record", None, Position::Bottom);
    }
    let dot = container(anim::pulse(t.s(6.0), t.error, true)).align_right(t.s(24.0)).padding(t.s(2.0));
    stack![face.ink(t.error).el(t, "Stop recording", None, Position::Bottom), dot].into()
}

/// A site's sign, or a globe where none is known.
pub fn sign_view<'a>(t: Tokens, sign: Option<&Sign>, size: f32, ink: Color) -> El<'a> {
    match sign {
        Some([small, large]) => iced::widget::image(if size < t.s(14.0) { small } else { large }.clone()).width(size).height(size).into(),
        None => icon("globe", size, ink).into(),
    }
}

impl App {
    /// A tab of the panel. `fits`: it is one of several under each other.
    pub(crate) fn web_page<'a>(&'a self, t: Tokens, id: u32, fits: bool) -> El<'a> {
        let Some(tab) = self.web.get(id) else { return space().into() };
        let mut page = column![self.web_bar(t, tab)];
        let body: El<'a> = if let Some(trouble) = self.web.trouble() {
            troubled(t, tab, trouble)
        } else if tab.is_empty() {
            self.web_empty(t, tab)
        } else if let Some(code) = &tab.place.failed {
            unreachable(t, tab, code)
        } else {
            if let Some(device) = &tab.device {
                page = page.push(self.device_bar(t, tab, device));
            }
            self.web_view(t, tab)
        };
        let page = page.push(container(body).width(Length::Fill).height(Length::Fill));
        if fits { container(page).height(t.s(CARD)).into() } else { page.into() }
    }

    fn web_bar<'a>(&'a self, t: Tokens, tab: &'a Tab) -> El<'a> {
        let shown = !tab.is_empty() && self.web.trouble().is_none();
        let loading = tab.place.loading || self.web.starting() && !tab.is_empty();
        let button = |name: &str, hint: &'static str, deed: Option<Deed>| IconBtn::new(name).small().on(deed.map(|deed| act(tab, deed))).el(t, hint, None, Position::Bottom);
        let again: El<'a> = if loading {
            let turning = container(icons::spinner("refresh-cw", t.s(14.0), t.muted_foreground, true)).center(t.s(24.0));
            ui::tip(t, quiet(turning, act(tab, Deed::Reload), t.accent, ui::RADIUS), "Loading\u{2026}", None, Position::Bottom)
        } else {
            button("refresh-cw", "Refresh", shown.then_some(Deed::Reload))
        };
        let steps = row![
            button("arrow-left", "Back", tab.place.back.then_some(Deed::Back)),
            button("arrow-right", "Forward", tab.place.forward.then_some(Deed::Forward)),
            again
        ]
        .spacing(2);
        let (there, marking) = (shown && tab.place.failed.is_none(), tab.marks.is_some());
        let hint = if marking { "Cancel annotation (Esc)" } else { "Annotate elements, regions, and drawings" };
        let mark = IconBtn::new("mouse-pointer-click").small().active(marking).on(there.then(|| act(tab, Deed::Mark))).el(t, hint, None, Position::Bottom);
        let kind = PopupKind::Page(tab.id);
        let open = self.popup.as_ref().is_some_and(|p| p.kind == kind);
        let more = IconBtn::new("ellipsis-vertical").small().active(open).on(shown.then_some(Msg::OpenPopup(kind))).el(t, "More", None, Position::Bottom);
        let line = row![
            steps,
            self.address(t, tab),
            mark,
            camera(t, tab, there),
            anim::probe(more, move |r| Msg::PillAt(kind, r)),
        ]
        .spacing(4)
        .align_y(Alignment::Center);
        let line = container(line).center_y(t.s(BAR) - 1.0).padding([0, 8]).width(Length::Fill);
        let progress = Progress { on: loading, ink: t.primary };
        stack![column![line, ui::rule_of(fade(t.border, 0.6))], container(progress).height(t.s(BAR)).align_y(Alignment::End)].into()
    }

    fn address<'a>(&'a self, t: Tokens, tab: &'a Tab) -> El<'a> {
        let (id, typing) = (tab.id, tab.typed.is_some());
        let words = tab.typed.as_deref().unwrap_or(&tab.place.url);
        let field = fields::input("Enter a URL", words, move |typed| Msg::Web(WebMsg::Typed(id, typed)), |field| {
            // A field at rest reads as plain text.
            field.id(address_id(id)).font(uifont::current()).size(t.s(12.0)).line_height(iced::Pixels(t.s(16.0))).padding(Padding { top: t.s(6.0), bottom: t.s(6.0), left: 9.0, right: 9.0 }).on_submit(Msg::Web(WebMsg::Go(id))).style(move |_, status| {
                let look = ui::field_style(t, status);
                match status {
                    text_input::Status::Focused { .. } => look,
                    text_input::Status::Hovered => text_input::Style { background: fade(t.muted, 0.4).into(), border: iced::border::rounded(ui::RADIUS), ..look },
                    _ => text_input::Style { background: Color::TRANSPARENT.into(), border: iced::border::rounded(ui::RADIUS), ..look },
                }
            })
        });
        let field = fields::heeded(field, move |focused| Msg::Web(WebMsg::Address(id, focused)));
        if typing || tab.is_empty() {
            return container(field).width(Length::Fill).into();
        }
        let out = IconBtn::new("external-link").small().on(act(tab, Deed::Outside)).el(t, "Open in system browser", None, Position::Bottom);
        // The end of a long address does not show through under it.
        let out = container(out).style(move |_| surface(crate::theme::mix_pub(t.background, t.muted, 0.4), Color::TRANSPARENT, ui::RADIUS));
        let out = container(out).align_right(Length::Fill).center_y(Length::Fill).padding(Padding { right: 2.0, ..Padding::ZERO });
        container(iced::widget::hover(field, out)).width(Length::Fill).height(t.s(28.0)).into()
    }

    /// The page, and what stands over it.
    fn web_view<'a>(&'a self, t: Tokens, tab: &'a Tab) -> El<'a> {
        let page = PageView { t, id: tab.id, browser: self.web.browser(), stage: &tab.stage, fit: tab.fit(), pointer: tab.pointer, marks: tab.marks.is_some(), tell: |id, act| Msg::Web(WebMsg::Act(id, act)) };
        let mut all = stack![page];
        if let Some(marks) = &tab.marks {
            all = all.push(tools(t, tab, marks));
        }
        if tab.zoomed.is_some_and(|at| at.elapsed() < ZOOM_SAID) {
            let words = text(format!("{:.0}%", tab.zoom * 100.0)).size(t.s(12.0)).line_height(iced::Pixels(t.s(16.0))).font(uifont::medium()).color(t.foreground);
            let pill = container(words).padding([4, 10]).style(move |_| container::Style {
                shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.1), offset: Vector::new(0.0, 4.0), blur_radius: 6.0 },
                ..surface(fade(t.popover, 0.95), fade(t.border, 0.7), 99.0)
            });
            all = all.push(container(pill).align_right(Length::Fill).padding(12));
        }
        if let Some((question, typed)) = &tab.asks {
            all = all.push(asked(t, tab, question, typed));
        }
        all.into()
    }

    /// What there is to open in a tab without a page.
    fn web_empty<'a>(&'a self, t: Tokens, tab: &'a Tab) -> El<'a> {
        let (recent, sites) = (self.web_recent(&tab.project), self.web.sites.as_deref().unwrap_or_default());
        if recent.is_empty() && sites.is_empty() {
            return container(ui::empty(t, "globe", "No preview yet", "Type a URL above, or run a dev script. Browser-ready localhost servers will show up here automatically.", None)).center(Length::Fill).into();
        }
        let head = |name: &str, words: &'static str| {
            let ink = t.muted_foreground;
            row![icon(name, t.s(16.0), ink), text(words).size(t.s(14.0)).line_height(iced::Pixels(t.s(20.0))).font(uifont::medium()).color(ink)].spacing(8).align_y(Alignment::Center)
        };
        let mut lists = Column::new().spacing(24);
        if !recent.is_empty() {
            let rows = recent.iter().take(RECENT).map(|visit| self.recent_row(t, tab, visit)).collect();
            lists = lists.push(column![head("history", "Recently used"), listed(t, rows)].spacing(12));
        }
        if !sites.is_empty() {
            let rows = sites.iter().map(|site| self.site_row(t, tab, site)).collect();
            let note = text("Select a live local server to open it in this browser tab.").size(t.s(12.0)).color(t.muted_foreground);
            lists = lists.push(column![head("radio-tower", "Local servers"), listed(t, rows), container(note).padding([0, 4])].spacing(12));
        }
        let lists = container(lists).max_width(t.s(COLUMN));
        container(smooth(t, container(lists).center_x(Length::Fill).padding([32, 20]), key_of(&("page-empty", tab.id)), false)).height(Length::Fill).into()
    }

    fn recent_row<'a>(&'a self, t: Tokens, tab: &'a Tab, visit: &'a Visit) -> El<'a> {
        let (label, when) = (browser::label(&visit.url), while_ago(visit.at));
        let (title, note) = if visit.title.is_empty() { (label.to_owned(), when) } else { (visit.title.clone(), format!("{label} \u{b7} {when}")) };
        let row = page_row(t, self.web.sign_of(&visit.url), title, note, Msg::Web(WebMsg::Visit(tab.id, visit.url.clone())));
        let x = quiet(container(icon("x", t.s(14.0), t.muted_foreground)).center(t.s(22.0)), Msg::Web(WebMsg::Forget(tab.project.clone(), visit.url.clone())), t.accent, 4.0);
        let x = ui::tip(t, x, "Remove from the list", None, Position::Left);
        iced::widget::hover(row, container(x).align_right(Length::Fill).center_y(Length::Fill).padding(Padding { right: 12.0, ..Padding::ZERO }))
    }

    fn site_row<'a>(&'a self, t: Tokens, tab: &'a Tab, site: &'a Site) -> El<'a> {
        let name = site.name.clone().unwrap_or_else(|| "Listening".to_owned());
        page_row(t, self.web.sign_of(&site.url), name, browser::host(&site.url).to_owned(), Msg::Web(WebMsg::Visit(tab.id, site.url.clone())))
    }

    /// The sizes a page can have (`BrowserDeviceToolbar.tsx`).
    fn device_bar<'a>(&'a self, t: Tokens, tab: &'a Tab, device: &'a Device) -> El<'a> {
        let width = self.surface_room();
        let kind = PopupKind::Devices(tab.id);
        let mut line = Row::new().spacing(2).align_y(Alignment::Center);
        if width >= 560.0 {
            line = line.push(container(text("Dimensions").size(t.s(11.0)).font(uifont::medium()).color(t.muted_foreground)).padding(Padding { right: 2.0, ..Padding::ZERO }));
        }
        let name = device.preset.and_then(|n| DEVICES.get(n)).map_or("Responsive", |d| d.0);
        let face = row![fit(name, t.s(12.0)).color(t.foreground).width(Length::Fill), icon("chevron-down", t.s(12.0), fade(t.foreground, 0.7))].spacing(4).align_y(Alignment::Center);
        let face = container(face).center_y(t.s(24.0)).padding([0, 7]).width(t.s(if width >= 440.0 { 144.0 } else { 96.0 }));
        let open = self.popup.as_ref().is_some_and(|p| p.kind == kind);
        line = line.push(anim::probe(quiet(face, Msg::OpenPopup(kind), t.accent, ui::RADIUS).selected(open, t.accent, None), move |r| Msg::PillAt(kind, r)));
        let fine = device.typed_size().is_some();
        let [wide, high] = device.fields();
        let side = |n: usize, typed: String| -> El<'a> {
            let id = tab.id;
            let hint = if n == 0 { "Width" } else { "Height" };
            let field = fields::input(hint, &typed, move |typed| Msg::Web(WebMsg::Side(id, n, typed)), |field| {
                // The digits of code fonts stand high in their line.
                field.font(uifont::code_font()).size(t.s(12.0)).line_height(iced::Pixels(t.s(16.0))).padding(Padding { top: t.s(5.0), bottom: t.s(3.0), left: 6.0, right: 6.0 }).width(t.s(56.0)).align_x(Alignment::Center).on_submit(act(tab, Deed::Resize)).style(move |_, status| {
                    let look = ui::field_style(t, status);
                    if fine { look } else { text_input::Style { border: look.border.color(fade(t.error, 0.64)), ..look } }
                })
            });
            fields::heeded(field, move |focused| if focused { Msg::Nothing } else { Msg::Web(WebMsg::Do(id, Deed::Resize)) })
        };
        let button = |name: &str, on: bool, deed: Deed, hint: &'static str| IconBtn::new(name).small().active(on).on(act(tab, deed)).el(t, hint, None, Position::Top);
        let locked = device.ratio.is_some();
        let line = line
            .push(side(0, wide))
            .push(text("\u{d7}").size(t.s(12.0)).color(t.muted_foreground))
            .push(side(1, high))
            .push(button(if locked { "link-2" } else { "unlink-2" }, locked, Deed::Lock, if locked { "Unlock aspect ratio" } else { "Lock aspect ratio" }))
            .push(button("screen-rotation", false, Deed::Rotate, "Rotate"))
            .push(space::horizontal())
            .push(button("x", false, Deed::Devices, "Close device toolbar"));
        column![container(line).center_y(t.s(DEVICE_BAR) - 1.0).padding([0, 6]).width(Length::Fill), ui::rule_of(fade(t.border, 0.7))].into()
    }

    /// The devices a page can be tried on.
    pub(crate) fn devices_popup<'a>(&'a self, t: Tokens, id: u32) -> El<'a> {
        let now = self.web.get(id).and_then(|tab| tab.device.as_ref()).map(|d| d.preset);
        let item = |label: &'static str, preset: Option<usize>| ui::item(label).selected(now == Some(preset)).on(Msg::Web(WebMsg::Do(id, Deed::Preset(preset))));
        let mut list = column![item("Responsive", None).el(t), ui::menu_label(t, "Standard")];
        for (n, (name, wide, high)) in DEVICES.iter().enumerate() {
            list = list.push(item(name, Some(n)).hint(t, format!("{wide} \u{d7} {high}")).el(t));
        }
        container(smooth_fit(t, list, key_of(&"page-devices"))).max_height(t.s(360.0)).into()
    }

    /// What else can be done with a page.
    pub(crate) fn page_popup<'a>(&'a self, t: Tokens, id: u32) -> El<'a> {
        let Some(tab) = self.web.get(id) else { return space().into() };
        let it = |label: &'static str, deed: Deed| ui::item(label).on(act(tab, deed)).el(t);
        let look = |label: &'static str, name: &'static str, look: Look| {
            let on = tab.look == look;
            let item = ui::item(label).icon(name).selected(on).on(act(tab, Deed::Wear(look)));
            if on { item.trail(icon("check", t.s(14.0), t.primary_text)) } else { item }.el(t)
        };
        let step = |name: &str, deed: Deed, hint: &'static str| IconBtn::new(name).small().on(act(tab, deed)).el(t, hint, None, Position::Top);
        let zoom = row![
            text("Zoom").size(t.s(13.0)).color(t.foreground),
            space::horizontal(),
            step("minus", Deed::Smaller, "Zoom out"),
            container(text(format!("{:.0}%", tab.zoom * 100.0)).size(t.s(12.0)).color(t.muted_foreground)).center_x(t.s(48.0)),
            step("plus", Deed::Larger, "Zoom in"),
            step("rotate-ccw", Deed::Plain, "Reset zoom"),
        ]
        .align_y(Alignment::Center);
        column![
            it("Hard reload", Deed::ReloadAll),
            it(if tab.device.is_some() { "Hide device toolbar" } else { "Show device toolbar" }, Deed::Devices),
            ui::menu_rule(t),
            ui::menu_label(t, "Appearance"),
            look("System", "monitor", Look::System),
            look("Light", "sun", Look::Light),
            look("Dark", "moon", Look::Dark),
            ui::menu_rule(t),
            container(zoom).center_y(t.s(ui::CONTROL)).padding(Padding { left: 8.0, right: 2.0, ..Padding::ZERO }),
            ui::menu_rule(t),
            it("Clear cookies", Deed::ClearCookies),
            it("Clear cache", Deed::ClearCache),
        ]
        .into()
    }

    /// The list of a page's field, if one is open: the browser would show it in a window of its own.
    pub(crate) fn page_list_layer<'a>(&'a self, t: Tokens) -> Option<El<'a>> {
        let tab = self.web.listing()?;
        let list = tab.list.as_ref()?;
        let field = tab.stage.place(list.at)?;
        let row_h = t.s(ui::CONTROL);
        let (mut rows, mut heading, mut height) = (Column::new(), "", 0.0);
        for choice in &list.choices {
            if choice.group != heading {
                heading = &choice.group;
                if !heading.is_empty() {
                    rows = rows.push(ui::menu_label(t, heading));
                    height += row_h;
                }
            }
            let item = ui::item(choice.words.as_str()).selected(choice.number == list.chosen);
            rows = rows.push(item.on((!choice.off).then_some(Msg::Web(WebMsg::Choose(Some(choice.number))))).el(t));
            height += row_h;
        }
        // As wide as its field, under it, or over it where there is more room.
        let width = field.width.max(t.s(120.0));
        let (under, over) = (self.window.height - field.y - field.height - 12.0, field.y - 12.0);
        let wanted = (height + 2.0 * ui::MENU_PAD).min(t.s(320.0));
        let below = wanted <= under || under >= over;
        let height = wanted.min(if below { under } else { over }).max(row_h);
        let top = if below { field.y + field.height + 2.0 } else { field.y - height - 2.0 };
        let menu = container(container(smooth_fit(t, rows, key_of(&("page-list", tab.id)))).max_height(height - 2.0 * ui::MENU_PAD)).width(width).padding(ui::MENU_PAD).style(ui::popover(t, ui::MENU_RADIUS));
        let left = field.x.min(self.window.width - width - 8.0).max(8.0);
        let close = Msg::Web(WebMsg::Choose(None));
        Some(stack![ui::around(close), container(anim::keys(solid(menu))).padding(Padding { top: top.max(8.0), left, ..Padding::ZERO })].into())
    }
}

/// Rows in one frame, with lines between them (`DiscoveryList`).
fn listed<'a>(t: Tokens, rows: Vec<El<'a>>) -> El<'a> {
    let mut list = Column::new();
    for (n, row) in rows.into_iter().enumerate() {
        if n > 0 {
            list = list.push(ui::rule_of(fade(t.border, 0.7)));
        }
        list = list.push(row);
    }
    container(list).padding(1).width(Length::Fill).clip(true).style(move |_| surface(Color::TRANSPARENT, fade(t.border, 0.7), 12.0)).into()
}

/// A page to open: its site's sign, its name, and where it is.
fn page_row<'a>(t: Tokens, sign: Option<&Sign>, title: String, note: String, open: Msg) -> El<'a> {
    let mark = container(sign_view(t, sign, t.s(16.0), t.muted_foreground)).center(t.s(28.0)).style(move |_| surface(fade(t.muted, 0.5), Color::TRANSPARENT, 6.0));
    let words = column![
        fit(title, t.s(14.0)).font(uifont::medium()).color(t.foreground).line(t.s(20.0)).width(Length::Fill),
        fit(note, t.s(12.0)).color(t.muted_foreground).line(t.s(16.0)).width(Length::Fill)
    ];
    let face = container(row![mark, words].spacing(12).align_y(Alignment::Center)).padding(Padding { top: 12.0, bottom: 12.0, left: 12.0, right: 40.0 }).width(Length::Fill);
    quiet(face, open, fade(t.accent, 0.4), 11.0).into()
}

/// What a page wants to know before it goes on, over it alone: the rest of the window goes on.
fn asked<'a>(t: Tokens, tab: &'a Tab, question: &'a Question, typed: &'a str) -> El<'a> {
    let id = tab.id;
    let host = browser::host(&tab.place.url);
    let (title, words, no, yes) = match question.kind {
        Asks::Seen => (format!("{host} says"), question.words.as_str(), None, "OK"),
        Asks::Yes | Asks::Text => (format!("{host} says"), question.words.as_str(), Some("Cancel"), "OK"),
        Asks::Leave => ("Leave this page?".to_owned(), "Changes you made may not be saved.", Some("Stay"), "Leave"),
    };
    let title = fit(title, t.s(14.0)).font(uifont::semibold()).color(t.foreground).width(Length::Fill);
    let words = text(words).size(t.s(13.0)).line_height(iced::Pixels(t.s(20.0))).color(t.foreground).wrapping(Wrapping::WordOrGlyph).width(Length::Fill);
    let mut body = column![title, container(smooth_fit(t, words, key_of(&("page-asks", id)))).max_height(t.s(240.0))].spacing(8);
    if question.kind == Asks::Text {
        let field = fields::input("Your answer", typed, move |words| Msg::Web(WebMsg::Word(id, words)), |field| {
            field.id(ANSWER_ID).font(uifont::current()).size(t.s(13.0)).padding([6, 10]).on_submit(Msg::Web(WebMsg::Answer(id, true))).style(move |_, status| ui::field_style(t, status))
        });
        body = body.push(field);
    }
    let mut buttons = row![space::horizontal()].spacing(8);
    if let Some(no) = no {
        buttons = buttons.push(ui::btn(no).on(Msg::Web(WebMsg::Answer(id, false))).el(t));
    }
    buttons = buttons.push(ui::btn(yes).primary().on(Msg::Web(WebMsg::Answer(id, true))).el(t));
    let card = container(body.push(container(buttons).padding(Padding { top: 8.0, ..Padding::ZERO }))).padding(16).max_width(t.s(400.0)).style(ui::popover(t, ui::CARD_RADIUS));
    // The page does not go on until it has its answer.
    let veil = opaque(mouse_area(container(space()).width(Length::Fill).height(Length::Fill).style(move |_| surface(fade(t.background, 0.4), Color::TRANSPARENT, 0.0))));
    stack![veil, container(opaque(solid(card))).center_x(Length::Fill).padding(24)].into()
}

/// Instead of a page that could not be loaded.
fn unreachable<'a>(t: Tokens, tab: &'a Tab, code: &'a str) -> El<'a> {
    let host = browser::host(&tab.place.url);
    let host = if host.is_empty() { tab.place.url.as_str() } else { host };
    let line = iced::Pixels(t.s(23.0));
    let quiet_text = |words: &'a str| text(words).size(t.s(14.0)).line_height(line).color(t.muted_foreground).wrapping(Wrapping::WordOrGlyph);
    let what = iced::widget::rich_text![
        iced::widget::span::<(), _>(host).font(uifont::semibold()).color(t.foreground),
        iced::widget::span(format!(": {}.", reason(code))).color(t.muted_foreground)
    ]
    .size(t.s(14.0))
    .line_height(line)
    .wrapping(Wrapping::WordOrGlyph);
    let mut said = column![message(t, "page-broken", "This site can\u{2019}t be reached"), what];
    if tab.details {
        let tries = ["Checking your connection", "Confirming the dev server is running", "Checking the proxy and the firewall"];
        let tries = Column::with_children(tries.map(|each| row![container(quiet_text("\u{2022}")).center_x(t.s(20.0)), quiet_text(each)].into()));
        let head = text("Try:").size(t.s(14.0)).font(uifont::medium()).color(t.foreground);
        said = said.push(space().height(24)).push(container(column![head, tries].spacing(8)).padding(16).width(Length::Fill).style(move |_| surface(fade(t.muted, 0.4), t.border, 8.0)));
    }
    said = said.push(space().height(32)).push(text(code).size(t.s(12.0)).color(fade(t.muted_foreground, 0.7)));
    let details = ui::btn(if tab.details { "Hide details" } else { "Details" }).on(act(tab, Deed::Details)).el(t);
    message_page(t, tab, said, vec![details, space::horizontal().into(), ui::btn("Reload").primary().on(act(tab, Deed::Reload)).el(t)])
}

/// Instead of any page, when there is no browser to show it with.
fn troubled<'a>(t: Tokens, tab: &'a Tab, trouble: Trouble<'a>) -> El<'a> {
    let missing = if cfg!(target_os = "linux") {
        "Polaris shows pages with a browser of this computer: Chrome, Edge, Brave, Chromium or Vivaldi. Install one of them, but not as a snap, which may not write into Polaris\u{2019}s folder, and look again."
    } else {
        "Polaris shows pages with a browser of this computer: Chrome, Edge, Brave, Chromium or Vivaldi. Install one of them, and look again."
    };
    let (title, why, again) = match trouble {
        Trouble::Missing => ("No browser to show pages with", missing, "Look again"),
        Trouble::Failed(why) => ("The browser is not running", why, "Start it again"),
    };
    let said = column![message(t, "globe", title), text(why).size(t.s(14.0)).line_height(iced::Pixels(t.s(23.0))).color(t.muted_foreground).wrapping(Wrapping::WordOrGlyph)];
    let mut buttons = vec![space::horizontal().into(), ui::btn(again).primary().on(act(tab, Deed::Restart)).el(t)];
    if !tab.is_empty() {
        buttons.insert(0, ui::btn("Open in system browser").on(act(tab, Deed::Outside)).el(t));
    }
    message_page(t, tab, said, buttons)
}

fn message<'a>(t: Tokens, name: &'static str, title: &'static str) -> El<'a> {
    let title = text(title).size(t.s(24.0)).line_height(1.25).font(uifont::semibold()).color(t.foreground).wrapping(Wrapping::WordOrGlyph);
    column![icon(name, t.s(48.0), fade(t.muted_foreground, 0.7)), space().height(24), title, space().height(12)].into()
}

fn message_page<'a>(t: Tokens, tab: &Tab, said: Column<'a, Msg>, buttons: Vec<El<'a>>) -> El<'a> {
    let said = container(smooth(t, said, key_of(&("page-message", tab.id)), false)).height(Length::Fill);
    let foot = container(Row::with_children(buttons).align_y(Alignment::Center)).padding(Padding { top: 32.0, ..Padding::ZERO });
    let page = container(column![said, foot]).max_width(t.s(COLUMN)).padding([48, 32]);
    container(page).center_x(Length::Fill).height(Length::Fill).style(move |_| surface(t.background, Color::TRANSPARENT, 0.0)).into()
}

/// The line under the address while a page loads. How far that is nobody knows: it is quick at
/// first and never quite there.
struct Progress {
    on: bool,
    ink: Color,
}

#[derive(Default)]
struct Course {
    began: Option<Instant>,
    ended: Option<(Instant, f32)>,
}

/// The share of the width after so many seconds: `cubic-bezier(0.1, 0.5, 0.2, 1)` from 4 % to 90 %.
fn filled(secs: f32) -> f32 {
    let x = (secs / FILLS).clamp(0.0, 1.0);
    let curve = |a: f32, b: f32, s: f32| 3.0 * (1.0 - s).powi(2) * s * a + 3.0 * (1.0 - s) * s * s * b + s.powi(3);
    let (mut from, mut to) = (0.0, 1.0);
    for _ in 0..16 {
        let middle = (from + to) / 2.0;
        if curve(0.1, 0.2, middle) < x { from = middle } else { to = middle }
    }
    0.04 + 0.86 * curve(0.5, 1.0, from)
}

impl Course {
    /// How far the line goes, and how strong it is.
    fn at(&self, now: Instant) -> (f32, f32) {
        let since = |at: Instant| now.saturating_duration_since(at).as_secs_f32();
        match (self.began, self.ended) {
            (Some(began), _) => (filled(since(began)), 1.0),
            (None, Some((at, from))) => (from + (1.0 - from) * (since(at) / 0.15).min(1.0), 1.0 - ((since(at) - 0.22) / 0.15).clamp(0.0, 1.0)),
            _ => (0.0, 0.0),
        }
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Progress {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Course>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Course::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fixed(2.0))
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(limits.max().width, 2.0))
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, _layout: Layout<'_>, _cursor: mouse::Cursor, _renderer: &iced::Renderer, _clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, _viewport: &Rectangle) {
        let Event::Window(window::Event::RedrawRequested(now)) = event else { return };
        let course = tree.state.downcast_mut::<Course>();
        match (self.on, course.began) {
            (true, None) => (course.began, course.ended) = (Some(*now), None),
            (false, Some(_)) => (course.began, course.ended) = (None, Some((*now, course.at(*now).0))),
            _ => {}
        }
        let moving = course.began.is_some_and(|at| now.saturating_duration_since(at).as_secs_f32() < FILLS);
        if moving || course.ended.is_some_and(|(at, _)| now.saturating_duration_since(at) < Duration::from_secs_f32(GOES)) {
            shell.request_redraw();
        }
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, _theme: &iced::Theme, _style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, _viewport: &Rectangle) {
        let (share, strength) = tree.state.downcast_ref::<Course>().at(Instant::now());
        if strength > 0.0 {
            let bounds = Rectangle { width: layout.bounds().width * share, ..layout.bounds() };
            let halo = Shadow { color: fade(self.ink, 0.5 * strength), offset: Vector::ZERO, blur_radius: 6.0 };
            renderer.fill_quad(Quad { bounds, border: iced::border::rounded(iced::border::right(1.0)), shadow: halo, ..Quad::default() }, fade(self.ink, strength));
        }
    }
}

impl<'a, M: 'a> From<Progress> for Element<'a, M> {
    fn from(line: Progress) -> Self {
        Element::new(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_is_quick_at_first_and_ends_with_the_page() {
        assert!((filled(0.0) - 0.04).abs() < 0.01 && (filled(9.0) - 0.9).abs() < 0.01);
        assert!(filled(1.0) > 0.45 && filled(1.0) < filled(2.0));
        let start = Instant::now();
        let at = |secs: f32| start + Duration::from_secs_f32(secs);
        let loads = Course { began: Some(start), ended: None };
        assert_eq!(loads.at(at(1.0)), (filled(1.0), 1.0));
        let done = Course { began: None, ended: Some((start, 0.5)) };
        assert_eq!((done.at(start), done.at(at(0.2)), done.at(at(GOES + 0.01))), ((0.5, 1.0), (1.0, 1.0), (1.0, 0.0)));
        assert_eq!(Course::default().at(start), (0.0, 0.0));
    }

    #[test]
    fn a_visit_is_a_while_ago() {
        let now = polaris_core::model::now_secs();
        assert_eq!([0, 30, 90, 7300, 200_000].map(|past| while_ago(now - past)), ["just now", "just now", "1m ago", "2h ago", "2d ago"]);
        assert_eq!(while_ago(now + 60), "just now", "the clock was set back");
    }

    #[test]
    fn every_reason_reads_as_the_end_of_a_sentence() {
        for code in ["ERR_CONNECTION_REFUSED", "ERR_PAGE_CRASHED", "ERR_SOMETHING"] {
            assert!(!reason(code).ends_with('.') && reason(code).starts_with(char::is_uppercase));
        }
    }
}
