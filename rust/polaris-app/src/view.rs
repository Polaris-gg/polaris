//! Drawing: the window's frame, the pages and the overlays. Colors come from `Tokens` (the web
//! UI's CSS tokens) and the layout follows the Electron app. The chat itself is in `chat.rs`.

use crate::app::*;
use crate::bot::{Mood, Tone};
use crate::frame::FRAMED;
use crate::fx;
use crate::icons::icon;
use crate::own_icons::{IconMsg, Of};
use crate::slides::Side;
use crate::theme::Tokens;
use iced::widget::{
    button, canvas, column, container, mouse_area, pick_list, row, space, stack, text_input,
};
use crate::ui::{self, IconBtn, Position};
use crate::uifont::text;
use iced::{Alignment, Background, Border, Color, Element, Length, Padding, Shadow, Vector};
use polaris_core::model::*;

/// The sidebar without the 1 px line along its edge (256 with it, as in the Electron app).
pub const SIDEBAR_WIDTH: f32 = 255.0;
/// The title bar's height, which the sidebar's header shares (the Electron app's on Windows).
pub const BAR: f32 = 40.0;

/// One of the window's own buttons, drawn like the system's: a thin 10 px glyph in a 46 px cell
/// that lights up under the pointer (red for Close).
#[derive(Clone, Copy)]
enum Caption {
    Minimize,
    Maximize,
    Close,
}

struct CaptionGlyph(Caption, Tokens);

impl canvas::Program<Msg> for CaptionGlyph {
    type State = ();

    fn draw(&self, _: &(), renderer: &iced::Renderer, _: &iced::Theme, bounds: iced::Rectangle, cursor: iced::mouse::Cursor) -> Vec<canvas::Geometry> {
        let (kind, t) = (self.0, self.1);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let over = cursor.is_over(bounds);
        let close = matches!(kind, Caption::Close);
        if over {
            let fill = if close { Color::from_rgb8(0xc4, 0x2b, 0x1c) } else { Color { a: if t.dark { 0.08 } else { 0.06 }, ..t.foreground } };
            // Close sits in the window's corner and follows its curve.
            let radius = iced::border::Radius { top_right: if close { crate::cover::INNER_RADIUS } else { 0.0 }, ..Default::default() };
            frame.fill(&canvas::Path::rounded_rectangle(iced::Point::ORIGIN, bounds.size(), radius), fill);
        }
        let ink = if over && close { Color::WHITE } else { t.foreground };
        // On half pixels, so 1 px lines stay sharp.
        let (x, y) = ((bounds.width / 2.0).floor() + 0.5, (bounds.height / 2.0).floor() + 0.5);
        let path = match kind {
            Caption::Minimize => canvas::Path::line(iced::Point::new(x - 5.0, y), iced::Point::new(x + 5.0, y)),
            Caption::Maximize => canvas::Path::rounded_rectangle(iced::Point::new(x - 5.0, y - 5.0), iced::Size::new(10.0, 10.0), 1.5.into()),
            Caption::Close => canvas::Path::new(|p| {
                p.move_to(iced::Point::new(x - 5.0, y - 5.0));
                p.line_to(iced::Point::new(x + 5.0, y + 5.0));
                p.move_to(iced::Point::new(x + 5.0, y - 5.0));
                p.line_to(iced::Point::new(x - 5.0, y + 5.0));
            }),
        };
        // Slanted lines of just 1 px come out thin.
        frame.stroke(&path, canvas::Stroke::default().with_color(ink).with_width(if close { 1.1 } else { 1.0 }));
        vec![frame.into_geometry()]
    }
}

impl crate::still::Shape for CaptionGlyph {
    fn look(&self, _: &(), over: bool) -> u64 {
        crate::still::look_of((self.0 as u8, self.1.dark, crate::still::ink(self.1.foreground), over))
    }
}

/// How wide each of the window's buttons is.
pub(crate) const CAPTION: f32 = 46.0;
/// What they take of a title bar's right end. On a Mac the window has the system's (`frame.rs`).
pub(crate) const CAPTIONS: f32 = if FRAMED { 0.0 } else { 3.0 * CAPTION };

/// What an end of a title bar has of the window's corner: the sidebar's switch at the left, the
/// window's buttons at the right.
#[derive(Clone, Copy)]
pub(crate) enum Corner {
    Here,
    /// Its place: they lie over the bar.
    Kept,
    /// This is no corner of the window.
    Else,
}

impl Corner {
    fn at<'a>(self, what: impl FnOnce() -> El<'a>, wide: f32) -> Option<El<'a>> {
        match self {
            Corner::Here => Some(what()),
            Corner::Kept => Some(space().width(wide).into()),
            Corner::Else => None,
        }
    }
}

/// Minimize, maximize and close, at the right end of the title bar.
pub(crate) fn caption_buttons<'a>(t: Tokens) -> El<'a> {
    if FRAMED {
        return space().into();
    }
    let one = |kind: Caption, msg: Msg| -> El<'a> { mouse_area(crate::still::still(CaptionGlyph(kind, t)).width(CAPTION).height(t.s(BAR))).on_press(msg).into() };
    row![one(Caption::Minimize, Msg::Minimize), one(Caption::Maximize, Msg::ToggleMaximize), one(Caption::Close, Msg::CloseWindow)].into()
}

pub type El<'a> = Element<'a, Msg>;

pub(crate) use crate::chat::CopyViewer;
pub use crate::chat::{clip_chars, md_style, tool_icon};

/// A dialog or menu card over a backdrop that closes it: clicks on the card's
/// own blank parts stop here instead of falling through to the backdrop.
pub fn solid<'a>(card: impl Into<El<'a>>) -> El<'a> {
    iced::widget::mouse_area(card).on_press(Msg::Nothing).on_right_press(Msg::Nothing).into()
}

pub fn surface(bg: Color, border: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg)),
        border: Border { color: crate::theme::edge(bg, border), width: if border.a > 0.0 { 1.0 } else { 0.0 }, radius: radius.into() },
        ..Default::default()
    }
}

/// Popups, menus and pickers sit on this surface.
pub fn popup_bg(t: Tokens) -> Color {
    t.popover
}

/// A flat button whose hover background fades in and out (`anim::Hover`)
/// instead of snapping, like the web app's `transition-colors`.
pub trait Flat<'a> {
    fn flat(self, bg: Option<Color>, hover: Color, fg: Color, radius: f32) -> El<'a>;
}

impl<'a> Flat<'a> for iced::widget::Button<'a, Msg> {
    fn flat(self, bg: Option<Color>, hover: Color, fg: Color, radius: f32) -> El<'a> {
        let b = self.style(move |_, status| button::Style {
            // A press darkens a little on top of the hover.
            background: (status == button::Status::Pressed).then_some(Background::Color(Color { a: 0.12, ..Color::BLACK })),
            text_color: fg,
            border: Border { radius: radius.into(), ..Default::default() },
            snap: false,
            ..button::Style::default()
        });
        let face = crate::anim::hover(b, hover, radius);
        match bg {
            Some(bg) => face.base(bg, None, Shadow::default()).into(),
            None => face.into(),
        }
    }
}

pub fn input_style(t: Tokens, status: text_input::Status) -> text_input::Style {
    crate::ui::field_style(t, status)
}

pub fn ghost_pick<'a, T, L, V>(
    t: Tokens,
    options: L,
    selected: Option<V>,
    on: impl Fn(T) -> Msg + 'a,
) -> pick_list::PickList<'a, T, L, V, Msg>
where
    T: ToString + PartialEq + Clone + 'a,
    L: std::borrow::Borrow<[T]> + 'a,
    V: std::borrow::Borrow<T> + 'a,
{
    crate::ui::select(t, options, selected, on)
}

/// Eased wheel scrolling with a fading scrollbar (`anim::SmoothScroll`).
pub fn smooth<'a>(t: Tokens, content: impl Into<El<'a>>, key: u64, bottom: bool) -> El<'a> {
    crate::anim::smooth_scroll(content, key, bottom, Color { a: 0.5, ..t.muted_foreground })
}

/// [`smooth`] over a page that is shown at a part of it.
pub fn smooth_seek<'a>(t: Tokens, content: impl Into<El<'a>>, key: u64, seek: Option<crate::anim::Seek>) -> El<'a> {
    crate::anim::smooth_scroll_seek(content, key, Color { a: 0.5, ..t.muted_foreground }, seek)
}

/// [`smooth`] that is only as tall as its content and scrolls once it runs out of room.
pub fn smooth_fit<'a>(t: Tokens, content: impl Into<El<'a>>, key: u64) -> El<'a> {
    crate::anim::smooth_scroll_fit(content, key, Color { a: 0.5, ..t.muted_foreground })
}

/// [`smooth`], or [`smooth_fit`], over which something is dragged (`pulls`): near its upper and its
/// lower edge it moves by itself. `seek`: what is to come into sight.
pub fn smooth_pulled<'a>(t: Tokens, content: impl Into<El<'a>>, key: u64, fit: bool, pulls: bool, seek: Option<crate::anim::Seek>) -> El<'a> {
    crate::anim::smooth_scroll_pulled(content, key, Color { a: 0.5, ..t.muted_foreground }, fit, pulls, seek)
}

/// [`smooth_fit`] for a text that is to be read to its end, on `paper`.
pub fn smooth_whole<'a>(t: Tokens, content: impl Into<El<'a>>, key: u64, paper: Color) -> El<'a> {
    crate::anim::smooth_scroll_whole(content, key, Color { a: 0.5, ..t.muted_foreground }, paper)
}

pub fn key_of<K: std::hash::Hash>(k: &K) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    k.hash(&mut h);
    h.finish()
}

/// What a thread's bot does (`orbie.ts`): hops while running, dozes off after
/// 30 minutes without activity, otherwise awake.
pub fn mood_for(running: bool, updated_at: u64) -> Mood {
    if running {
        Mood::Working
    } else if now_secs().saturating_sub(updated_at) >= 30 * 60 {
        Mood::Sleeping
    } else {
        Mood::Idle
    }
}

/// Cuts `s` to `max` characters with an ellipsis (Iced has no text-overflow).
pub fn ellipsize(s: &str, max: usize) -> String {
    let line = s.lines().next().unwrap_or("");
    if line.chars().count() <= max {
        return line.to_owned();
    }
    let cut: String = line.chars().take(max.saturating_sub(1)).collect();
    format!("{} …", cut.trim_end().trim_end_matches('…').trim_end_matches("..."))
}

pub fn ago(ts: u64) -> String {
    let d = now_secs().saturating_sub(ts);
    match d {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", d / 60),
        3600..=86399 => format!("{}h", d / 3600),
        _ => format!("{}d", d / 86400),
    }
}

/// The same in words: "just now", "5m ago".
pub fn while_ago(ts: u64) -> String {
    match ago(ts).as_str() {
        "now" => "just now".to_owned(),
        age => format!("{age} ago"),
    }
}

/// Orbie, the assistant's own bot (a ball in the brand color).
pub fn orbie<'a>(t: Tokens, size: f32, mood: Mood, live: bool) -> El<'a> {
    crate::mascot::face(crate::bot::ORBIE_SHAPE, Tone::orbie(t.dark), size, mood, live, 0x0b1e)
}

/// A project's sign: the icon the user gave it, else its own bot with a shape (`botLook.ts`) and a
/// color (`projectIdentity.ts`) from its name.
pub fn project_bot<'a, 'b>(t: Tokens, project: impl Into<Option<&'b Project>>, size: f32, mood: Mood, live: bool) -> El<'a> {
    let project = project.into();
    if let Some(picture) = project.and_then(|p| crate::own_icons::picture::of(p, size, 1.0)) {
        return picture;
    }
    match project.and_then(|p| p.icon.as_ref()) {
        Some(icon) => crate::own_icons::own(t, icon, size),
        None => tinted_bot(t, project.map_or("?", |p| &p.name), size, mood, live, None),
    }
}

/// A project's bot that takes the running turn's effort colour while it works.
pub fn tinted_bot<'a>(t: Tokens, name: &str, size: f32, mood: Mood, live: bool, tier: Option<Tone>) -> El<'a> {
    let tone = tier.filter(|_| mood == Mood::Working).unwrap_or_else(|| Tone::project(name, t.dark));
    crate::mascot::face(crate::beam::shape_for(name) as usize, tone, size, mood, live, crate::bot::seed_of(name))
}

/// The bot colour for a thread's effort level (`OrbieAvatar.tsx`): the tier's
/// first beam colour. High is the rainbow tier, which keeps the project colour.
pub(crate) fn effort_tone(t: Tokens, effort: Option<&str>) -> Option<Tone> {
    let slot = match fx::tier_for(Some(effort.unwrap_or(polaris_core::catalog::DEFAULT_LEVEL))) {
        fx::Tier::Low => 0,
        fx::Tier::Medium => 1,
        fx::Tier::XHigh => 2,
        fx::Tier::Max => 3,
        _ => return None,
    };
    Some(Tone::tier(slot, t.dark))
}

/// A project's bot gray and thinned out: for threads that are put away.
pub fn faded_bot<'a, 'b>(t: Tokens, project: impl Into<Option<&'b Project>>, size: f32) -> El<'a> {
    let project = project.into();
    if let Some(picture) = project.and_then(|p| crate::own_icons::picture::of(p, size, 0.5)) {
        return picture;
    }
    if let Some(icon) = project.and_then(|p| p.icon.as_ref()) {
        return crate::own_icons::faded(t, icon, size);
    }
    let name = project.map_or("?", |p| &p.name);
    crate::mascot::face(crate::beam::shape_for(name) as usize, Tone::Faded, size, Mood::Idle, false, crate::bot::seed_of(name))
}

pub fn provider_glyph<'a>(t: Tokens, p: ProviderKind) -> El<'a> {
    crate::icons::provider_logo(crate::pages::logo_id(p), t.s(13.0), t)
}

/// The tools behind the sidebar's Tools button, in the order of their list: the page, its name in
/// the saved layout, its label and its icon (`polaris/hub/toolsHub.ts`).
pub const TOOLS: [(Page, &str, &str, &str); 5] = [
    (Page::Skills, "skills", "Skills", "book-open"),
    (Page::Import, "import", "Import", "download"),
    (Page::Usage, "usage", "Usage", "chart-no-axes-column"),
    (Page::PullRequests, "pulls", "Pull requests", "git-pull-request"),
    (Page::Combined, "combined", "Combined review", "git-compare"),
];

/// A tool's entry of [`TOOLS`]; any other page counts as the first tool.
pub fn tool_of(page: Page) -> (Page, &'static str, &'static str, &'static str) {
    TOOLS.iter().copied().find(|x| x.0 == page).unwrap_or(TOOLS[0])
}

/// One name of a title bar's path: the page itself in the foreground, what leads to it quieter.
pub(crate) fn crumb<'a>(t: Tokens, label: &str, current: bool) -> El<'a> {
    crate::fit::fit(label.to_owned(), t.s(14.0)).font(crate::uifont::medium()).color(if current { t.foreground } else { t.muted_foreground }).into()
}

/// The slash between two names of a path.
pub(crate) fn slash<'a>(t: Tokens) -> El<'a> {
    text("/").size(t.s(14.0)).color(ui::fade(t.muted_foreground, 0.55)).into()
}

/// Thin invisible handles around the window so a borderless window can still be resized.
fn resize_edges<'a>() -> El<'a> {
    use iced::mouse::Interaction as I;
    use iced::window::Direction as D;
    let h = |dir: D, w: Length, hh: Length, i: I| -> El<'a> {
        mouse_area(space().width(w).height(hh)).on_press(Msg::ResizeEdge(dir)).interaction(i).into()
    };
    let e = 6.0;
    column![
        row![h(D::NorthWest, e.into(), e.into(), I::ResizingDiagonallyDown), h(D::North, Length::Fill, e.into(), I::ResizingVertically), h(D::NorthEast, e.into(), e.into(), I::ResizingDiagonallyUp)].height(e),
        row![h(D::West, e.into(), Length::Fill, I::ResizingHorizontally), space().width(Length::Fill), h(D::East, e.into(), Length::Fill, I::ResizingHorizontally)].height(Length::Fill),
        row![h(D::SouthWest, e.into(), e.into(), I::ResizingDiagonallyUp), h(D::South, Length::Fill, e.into(), I::ResizingVertically), h(D::SouthEast, e.into(), e.into(), I::ResizingDiagonallyDown)].height(e),
    ]
    .into()
}

impl App {
    /// The window: the page, with every text field's Ctrl+V reading the system clipboard.
    pub fn window_view(&self) -> El<'_> {
        crate::fields::root(self.view())
    }

    pub fn view(&self) -> El<'_> {
        let t = self.tokens();
        crate::mascot::set(self.settings().mascot);
        let st = self.settings();
        crate::winter::set(crate::winter::Season { snow: st.snow && !self.stands_still(), ice: st.ice && !st.calm, dark: t.dark });
        if self.companion.studio { return self.star_view(t); }
        // Transparent mode: the page, the sidebar and what opens over them let what is behind through.
        let glass = self.glass();
        let page_t = glass.map_or(t, |solid| t.glass(solid));
        let shut = self.sidebar_hidden();
        let leaves = shut && self.leaving(Side::Sidebar);
        let side: El<'_> = match self.page {
            _ if shut && !leaves => space().into(),
            Page::Chat | Page::Dashboard | Page::Workspace | Page::Skills | Page::Usage | Page::Import | Page::PullRequests | Page::Combined => self.sidebar(page_t),
            Page::Settings(s) => self.settings_sidebar(page_t, s),
        };
        let main = match self.page {
            Page::Dashboard => self.with_bar(page_t, "Dashboard", self.board_bar(page_t), self.dashboard_page(page_t)),
            Page::Workspace => self.workspace_page(page_t),
            Page::Skills => self.skills_page(page_t),
            Page::Usage => {
                let controls: El<'_> = if self.usage_bar_fits(page_t) { self.usage_controls(page_t) } else { space().into() };
                self.with_tool_bar(page_t, controls, self.usage_page(page_t))
            }
            Page::Import => self.with_tool_bar(page_t, space().into(), self.import_page(page_t)),
            Page::PullRequests => self.with_tool_bar(page_t, space().into(), self.pulls_page(page_t)),
            Page::Combined => self.with_tool_bar(page_t, self.combined_controls(page_t), self.combined_page(page_t)),
            Page::Chat => self.chat_pane(page_t),
            Page::Settings(s) => self.with_bar(page_t, &format!("Settings / {}", s.label()), space().into(), self.settings_page(page_t, s)),
        };
        let frame_bg = if t.dark { Color::from_rgb8(0x07, 0x07, 0x0a) } else { Color::from_rgb8(0xe9, 0xe9, 0xec) };
        // With a picture behind the window the sidebar turns to glass and the
        // page lets it through.
        let backdrop = self.backdrop();
        crate::anim::set_veils(backdrop.is_none() && glass.is_none());
        // Pages fade and rise in when you switch (`key` changes).
        let page_key = key_of(&(format!("{:?}", self.page), (self.page == Page::Chat).then_some(self.scene)));
        crate::anim::page(page_key);
        let inner = crate::cover::INNER_RADIUS;
        let main: El<'_> = crate::anim::reveal(main, t.background, inner).rise(6.0).duration(0.22).key(page_key).into();
        let side_key = key_of(&matches!(self.page, Page::Settings(_)));
        let side: El<'_> = crate::anim::reveal(side, t.sidebar, inner).rise(4.0).duration(0.2).key(side_key).still(self.moves(Side::Sidebar)).into();
        let page_bg = if backdrop.is_some() { Color::TRANSPARENT } else { Color { a: glass.unwrap_or(1.0), ..t.background } };
        // One rounded window, the sidebar and the main area side by side with a
        // hairline between them, as in the Electron app.
        let side_bg = self.sidebar_bg(t);
        // A bar along the window's left edge: its outer corners follow the window's, 1 px inside the
        // border; its inner edge is straight with a hairline, as in the Electron app. (No shadow: iced
        // cannot clip one, and it haloed the window's left corners.)
        // The snow falls behind what is on the sidebar and the page, in front of their color.
        let side = stack![crate::winter::flakes(self.window), side];
        let main = stack![crate::winter::flakes(self.window), main];
        let side_panel = container(side).width(SIDEBAR_WIDTH).height(Length::Fill).style(move |_| container::Style {
            background: Some(Background::Color(side_bg)),
            border: Border { radius: iced::border::Radius { top_left: inner, bottom_left: inner, top_right: 0.0, bottom_right: 0.0 }, ..Default::default() },
            text_color: Some(t.foreground),
            ..Default::default()
        });
        let divider = container(space().width(1)).height(Length::Fill).style(move |_| surface(t.sidebar_line, Color::TRANSPARENT, 0.0));
        let main_panel = container(main).width(Length::Fill).height(Length::Fill);
        let _ = frame_bg;
        // Folded away, the sidebar leaves the whole window to the page. An empty place stays before
        // the page then: it remains the second, and with that what it is (`Reveal`, the keyboard).
        let side = row![side_panel, divider];
        let (beside, over): (El<'_>, Option<El<'_>>) = match shut {
            false => (self.coming(Side::Sidebar, true, side), None),
            true => (space().into(), leaves.then(|| self.going(page_t, Side::Sidebar, side))),
        };
        let body = stack![row![beside, main_panel], over];
        let base = container(body)
            .padding(crate::frame::LINE)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(page_bg)),
                border: Border { color: crate::theme::edge(t.background, t.input), width: crate::frame::LINE, radius: crate::cover::WINDOW_RADIUS.into() },
                text_color: Some(t.foreground),
                ..Default::default()
            });
        let base = crate::winter::frost(base, crate::cover::WINDOW_RADIUS).ice(0.7).el();
        let mut layers = match backdrop {
            Some(shown) => self.over_backdrop(t, shown, base),
            None => stack![base],
        };
        // From here on everything lies over the page.
        let t = glass.map_or(t, |solid| t.glass_over(solid));
        if let Some(list) = self.mention_layer(t) {
            layers = layers.push(list);
        }
        if let Some(list) = self.stash_layer(t) {
            layers = layers.push(list);
        }
        if let Some(cite) = self.cite_layer(t) {
            layers = layers.push(cite);
        }
        if let Some(field) = self.comment_layer(t) {
            layers = layers.push(field);
        }
        if let Some(menu) = &self.menu {
            layers = layers.push(self.menu_overlay(t, menu));
        }
        if let Some(menu) = &self.thread_menu {
            layers = layers.push(self.thread_menu_overlay(t, menu));
        }
        if let Some(menu) = &self.keywords.menu {
            layers = layers.push(self.keyword_menu_overlay(t, menu));
        }
        if let Some((s, at)) = self.panel.tab_menu {
            layers = layers.push(self.tab_menu_overlay(t, s, at));
        }
        if let Some(menu) = &self.link_menu {
            layers = layers.push(self.link_menu_overlay(t, menu));
        }
        if let Some(menu) = &self.file_menu {
            layers = layers.push(self.file_menu_overlay(t, menu));
        }
        if let Some(menu) = self.term_menu_layer(t) {
            layers = layers.push(menu);
        }
        if let Some(list) = self.page_list_layer(t) {
            layers = layers.push(list);
        }
        if let Some(card) = self.marks_layer(t) {
            layers = layers.push(card);
        }
        if self.filter_open {
            layers = layers.push(self.filter_overlay(t));
        }
        if let Some(menu) = self.doc_menu(t) {
            layers = layers.push(menu);
        }
        if let Some(menu) = &self.plan_menu {
            layers = layers.push(self.plan_menu_overlay(t, menu));
        }
        // Dialogs: hidden for the one frame the window is captured, then over a blurred copy of it.
        let capturing = matches!(self.frost, Frost::Capturing);
        if let Frost::Open { since, picture } = &self.frost {
            let dim = Color::from_rgba(0.0, 0.0, 0.0, if t.dark { 0.38 } else { 0.22 });
            // Over a see-through window the blurred copy would show the sharp page through it: dim only.
            layers = layers.push(crate::anim::scrim(dim, picture.clone().filter(|_| glass.is_none()), *since));
        }
        if let Some(a) = self.add.as_ref().filter(|_| !capturing) {
            layers = layers.push(self.add_project_overlay(t, a));
        }
        if let Some(np) = self.new_pull.as_ref().filter(|_| !capturing) {
            layers = layers.push(self.new_pull_overlay(t, np));
        }
        if let Some(d) = self.ship.dialog.as_ref().filter(|_| !capturing) {
            layers = layers.push(self.ship_overlay(t, d));
        }
        if let Some(save) = self.plan_save.as_ref().filter(|_| !capturing) {
            layers = layers.push(self.plan_save_overlay(t, save));
        }
        if let Some(r) = self.rewind.as_ref().filter(|_| !capturing) {
            layers = layers.push(self.rewind_overlay(t, r));
        }
        if let Some(choosing) = self.choosing.as_ref().filter(|_| !capturing) {
            layers = layers.push(self.icon_overlay(t, choosing));
        }
        if let Some(dialog) = self.doc_dialog(t).filter(|_| !capturing) {
            layers = layers.push(dialog);
        }
        if let Some(dialog) = self.skill_dialog(t).filter(|_| !capturing) {
            layers = layers.push(dialog);
        }
        if let Some(closing) = self.terms.asked.as_ref().filter(|_| !capturing) {
            layers = layers.push(self.term_close_overlay(t, closing));
        }
        if let Some(g) = self.roblox.as_ref().filter(|_| !capturing) {
            layers = layers.push(self.roblox_overlay(t, g));
        }
        if let Some(e) = self.scripts.editing.as_ref().filter(|_| !capturing) {
            layers = layers.push(self.script_overlay(t, e));
        }
        if let Some(pop) = &self.popup {
            layers = layers.push(self.popup_overlay(t, pop));
        }
        if let Some(menu) = self.open_model_menu() {
            layers = layers.push(self.model_menu_overlay(t, menu));
        }
        if self.fresh_open && !capturing {
            layers = layers.push(self.fresh_overlay(t));
        }
        if self.drop_hover && self.page == Page::Chat && self.active_thread.is_some() {
            layers = layers.push(self.drop_overlay(t));
        }
        if let Some(sides) = self.split_layer(t) {
            layers = layers.push(sides);
        }
        if let Some(v) = &self.viewer {
            layers = layers.push(self.viewer_overlay(t, v));
        }
        if let Some(p) = self.palette.as_ref().filter(|_| !capturing) {
            layers = layers.push(self.palette_overlay(t, p));
        }
        if let Some(notes) = self.notes_overlay(t) {
            layers = layers.push(notes);
        }
        // For screenshots, a pointer that follows a script (`shot::puppet`).
        crate::shot::puppet(layers.push((!FRAMED).then(resize_edges)))
    }

    /// The sidebar's color (see-through over a background picture and in transparent mode, where
    /// it lies over the page color and only deepens it).
    pub fn sidebar_bg(&self, t: Tokens) -> Color {
        if let Some(solid) = self.glass() {
            return Color { a: solid * 0.5, ..t.sidebar };
        }
        if self.backdrop().is_some() { Color { a: 0.72, ..t.sidebar } } else { t.sidebar }
    }

    /// The sidebar is folded away. Settings always shows its list of sections there.
    pub fn sidebar_hidden(&self) -> bool {
        self.sidebar_closed && !matches!(self.page, Page::Settings(_))
    }

    /// The title bar: left content, right content and the window buttons. Drags the window.
    pub fn bar<'a>(&self, t: Tokens, left: El<'a>, right: El<'a>) -> El<'a> {
        self.bar_line(t, left, right, Corner::Here, Corner::Here)
    }

    /// [`Self::bar`] for a part of the window's width: `first` and `last` are its two ends.
    pub(crate) fn bar_line<'a>(&self, t: Tokens, left: El<'a>, right: El<'a>, first: Corner, last: Corner) -> El<'a> {
        let first = first.at(|| self.sidebar_switch(t), t.s(ui::CONTROL) + self.corner_left(13.0) + 11.0).filter(|_| self.sidebar_hidden());
        let last = last.at(|| caption_buttons(t), CAPTIONS);
        let line = row![first.unwrap_or_else(|| space().width(20).into()), container(left).width(Length::Fill), right, space().width(12)].push(last).align_y(Alignment::Center);
        mouse_area(container(line).center_y(t.s(BAR)).width(Length::Fill)).on_press(Msg::DragWindow).on_double_click(Msg::ToggleMaximize).into()
    }

    /// The sidebar's toggle, which keeps its corner while the sidebar is folded away.
    pub(crate) fn sidebar_switch<'a>(&self, t: Tokens) -> El<'a> {
        let switch = IconBtn::new("panel-left").on(Msg::ToggleSidebar).el(t, "Toggle sidebar", crate::keys::hint(crate::keys::Action::Sidebar), Position::Bottom);
        container(switch).padding(Padding { left: self.corner_left(13.0), right: 11.0, ..Padding::ZERO }).into()
    }

    /// A page under its title bar. "Settings / General" reads as a path (`WorkspaceBreadcrumb.tsx`).
    fn with_bar<'a>(&self, t: Tokens, title: &str, right: El<'a>, body: El<'a>) -> El<'a> {
        let parts: Vec<&str> = title.split(" / ").collect();
        let mut left = iced::widget::Row::new().spacing(12).align_y(Alignment::Center);
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                left = left.push(slash(t));
            }
            left = left.push(crumb(t, part, i + 1 == parts.len()));
        }
        column![self.bar(t, left.into(), right), body].into()
    }

    /// A tool's page under "Tools / <its name>"; the name opens the list of tools
    /// (`polaris/hub/ToolsHubCrumbs.tsx`).
    pub(crate) fn with_tool_bar<'a>(&self, t: Tokens, right: El<'a>, body: El<'a>) -> El<'a> {
        let open = self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Tools);
        let name = row![crumb(t, tool_of(self.page).2, true), icon("chevron-down", t.s(14.0), t.muted_foreground)].spacing(6).align_y(Alignment::Center);
        let trigger = crate::chat::quiet(container(name).center_y(t.s(28.0)).padding([0, 10]), Msg::OpenPopup(PopupKind::Tools), t.accent, 8.0).selected(open, t.accent, None);
        let trigger = crate::anim::probe(trigger, |r| Msg::PillAt(PopupKind::Tools, r));
        // The name is a button 10 px wider than its text on each side, so it stands 2 px from the slash.
        let left = row![crumb(t, "Tools", false), space().width(12), slash(t), space().width(2), trigger].align_y(Alignment::Center);
        column![self.bar(t, left.into(), right), body].into()
    }

    /// The list under a tool's name: all of them, the one in view checked.
    pub(crate) fn tools_popup<'a>(&self, t: Tokens) -> El<'a> {
        let rows = TOOLS.iter().map(|(page, _, label, glyph)| {
            let row = ui::item(*label).icon(glyph).on(Msg::OpenTool(*page));
            if *page == self.page { row.trail(icon("check", t.s(16.0), t.foreground)).el(t) } else { row.el(t) }
        });
        ui::menu(t, 190.0, rows.collect::<Vec<_>>())
    }

    /// Shown while a file is dragged over a chat: a card that pops in over a dimmed window.
    fn drop_overlay<'a>(&'a self, t: Tokens) -> El<'a> {
        let card = container(
            column![
                container(icon("paperclip", t.s(26.0), t.primary_text)).padding(16).style(move |_| surface(t.primary_subtle, Color::TRANSPARENT, 99.0)),
                text("Drop to attach").size(t.s(20.0)),
                text("Release the file to add it to this message.").size(t.s(13.0)).color(t.muted_foreground),
            ]
            .spacing(10)
            .align_x(Alignment::Center),
        )
        .padding([28, 44])
        .style(move |_| container::Style {
            background: Some(Background::Color(popup_bg(t))),
            border: Border { color: t.primary, width: 1.5, radius: 20.0.into() },
            shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.45), offset: Vector::new(0.0, 14.0), blur_radius: 40.0 },
            ..Default::default()
        });
        stack![
            container(space()).width(Length::Fill).height(Length::Fill).style(move |_| surface(Color::from_rgba(0.0, 0.0, 0.0, 0.4), Color::TRANSPARENT, 0.0)),
            container(crate::anim::reveal(card, popup_bg(t), 20.0).rise(16.0).duration(0.22)).center(Length::Fill)
        ]
        .into()
    }

    /// "New chat" in the same project: pick what carries over.
    fn fresh_overlay<'a>(&'a self, t: Tokens) -> El<'a> {
        let option = |icon_name: &'static str, title: &'static str, hint: &'static str, mode: Fresh| -> El<'a> {
            button(
                row![
                    icon(icon_name, t.s(16.0), t.primary_text),
                    column![text(title).size(t.s(14.0)), text(hint).size(t.s(12.0)).color(t.muted_foreground)].spacing(2),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .on_press(Msg::FreshStart(mode))
            .width(Length::Fill)
            .padding([10, 12])
            .flat(None, t.accent, t.foreground, 10.0)
        };
        let card = container(
            column![
                text("New chat in this project").size(t.s(18.0)),
                text("The agent forgets this conversation. Choose what it keeps.").size(t.s(13.0)).color(t.muted_foreground),
                option("square-pen", "Clean slate", "Nothing carried over.", Fresh::Blank),
                option("scroll-text", "Start with /init", "The agent studies the project and writes it into CLAUDE.md first.", Fresh::Init),
                option("archive", "Carry a summary", "A compressed recap of this chat (requests, results, changed files) goes with your first message.", Fresh::Summary),
                row![
                    space::horizontal(),
                    button(text("Cancel").size(t.s(13.0))).on_press(Msg::FreshClose).padding([7, 16]).flat(None, t.accent, t.foreground, 8.0),
                ],
            ]
            .spacing(8),
        )
        .padding(20)
        .width(440)
        .style(move |_| container::Style {
            background: Some(Background::Color(popup_bg(t))),
            border: Border { color: crate::theme::edge(popup_bg(t), t.input), width: 1.0, radius: 16.0.into() },
            shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.45), offset: Vector::new(0.0, 14.0), blur_radius: 40.0 },
            ..Default::default()
        });
        stack![
            ui::behind(Msg::FreshClose),
            container(crate::anim::reveal(solid(card), popup_bg(t), 16.0).pop()).center(Length::Fill)
        ]
        .into()
    }

    // ------------------------------------------------------------ context menu

    /// Right-click on a project, or its settings button: what can be done with it. The same
    /// menu the threads have (`ui::menu`), so the arrow keys and Escape work in it.
    fn menu_overlay<'a>(&'a self, t: Tokens, menu: &'a ProjectMenu) -> El<'a> {
        let Some(p) = self.project(&menu.project_id) else { return space().into() };
        let id = p.id.clone();
        let it = |name: &'static str, label: &'static str, msg: Msg| ui::item(label).icon(name).on(msg);
        let (rows, height): (Vec<El<'a>>, f32) = match &menu.mode {
            Menu::Main => {
                let delete = if self.settings().confirm_delete { Msg::MenuMode(Menu::ConfirmDelete) } else { Msg::DeleteProject(id.clone()) };
                let mut rows = vec![
                    it("square-pen", "New thread", Msg::NewThread(id.clone())).el(t),
                    it("copy-plus", "Duplicate in a new thread", Msg::DuplicateProject(id.clone())).el(t),
                    it("pencil", "Rename…", Msg::MenuMode(Menu::Rename(p.name.clone()))).el(t),
                    ui::menu_rule(t),
                    it("shield", if p.isolated { "Turn isolation off" } else { "Isolate this project" }, Msg::Isolate(id.clone(), !p.isolated)).el(t),
                    it("copy", "Copy path", Msg::CopyPath(id.clone())).el(t),
                    it("folder-open", "Open folder", Msg::OpenFolder(id.clone())).el(t),
                    it("terminal", "Terminal", Msg::OpenTerminal(id.clone())).el(t),
                    it("git-pull-request", "Create pull request…", Msg::NewPull(crate::new_pull::NewPullMsg::Open(Some(id.clone())))).el(t),
                    ui::menu_rule(t),
                    it(if p.hidden { "eye" } else { "eye-off" }, if p.hidden { "Show" } else { "Hide" }, Msg::SetHidden(id.clone(), !p.hidden)).el(t),
                    it("trash", "Delete…", delete).danger().el(t),
                ];
                let mut lines = 11.0;
                if p.roblox {
                    rows.insert(3, it("box", "Roblox Studio setup", Msg::Roblox(crate::roblox_view::RobloxMsg::Open(id.clone()))).el(t));
                    lines += 1.0;
                }
                if p.icon.is_some() || p.picture.is_some() {
                    rows.insert(3, it("circle-off", "Remove icon", Msg::Icon(IconMsg::Remove(Of::Project(id.clone())))).el(t));
                    lines += 1.0;
                }
                rows.insert(3, it("shapes", "Choose icon…", Msg::Icon(IconMsg::Open(Of::Project(id.clone())))).el(t));
                (rows, lines * 28.0 + 2.0 * 9.0 + 8.0)
            }
            Menu::ConfirmDelete => {
                let ask = column![
                    text(format!("Delete “{}”?", p.name)).size(t.s(14.0)).font(crate::uifont::medium()),
                    text("Removes the project and its threads from Polaris. Files on disk are not touched.").size(t.s(12.0)).color(t.muted_foreground),
                ]
                .spacing(2);
                (vec![container(ask).padding([6, 8]).into(), it("trash", "Delete project", Msg::DeleteProject(id.clone())).danger().el(t), it("x", "Cancel", Msg::CloseMenu).el(t)], 150.0)
            }
            Menu::Rename(name) => {
                let field = crate::fields::input("Project name", name, Msg::RenameInput, |i| {
                    i.font(crate::uifont::current()).on_submit(Msg::RenameSubmit).size(t.s(14.0)).padding(6).style(move |_, s| input_style(t, s))
                });
                (vec![container(field).padding(4).into(), it("check", "Save", Msg::RenameSubmit).el(t)], 84.0)
            }
        };
        ui::floating(t, self.window, ui::menu(t, 230.0, rows), menu.at, iced::Size::new(t.s(230.0), t.s(height)), Msg::CloseMenu)
    }
}
