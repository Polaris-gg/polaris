//! Pointing at parts of a page, for the agent to know what is meant (`PickPreload.ts` in the
//! Electron app): the tools over the page, and the card for what is to be said about it. The marks
//! themselves are made beside the page, by `polaris_core::browser`.

use super::*;
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, text};
use crate::view::{El, solid};
use iced::widget::{container, row};
use iced::{Alignment, Background, Border, Color, Length, Padding, Point, Rectangle, Shadow, Vector};
use polaris_core::attachment::{self, Attachment};
use polaris_core::browser::{Marked, Tool};
use polaris_core::context::Quote;

/// The card for the comment: its width, and how tall it gets (`w-[360px]`, `max-h-24`).
const CARD_W: f32 = 360.0;
const LINES: usize = 4;
/// About so many signs stand in one of its lines.
const LINE: usize = 36;
const RADIUS: f32 = 12.0;
/// Between the card and what it is about, and the edges of the page.
const GAP: f32 = 8.0;
const FIELD: &str = "page-marks";

/// The tools: what they are called, what they do, and their keys on the page.
const TOOLS: [(Tool, &str, &str, &str); 4] = [
    (Tool::Select, "Select", "Select elements", "V"),
    (Tool::Area, "Region", "Draw a region or marquee-select elements", "R"),
    (Tool::Draw, "Draw", "Draw freehand", "D"),
    (Tool::Erase, "Erase", "Remove an annotation target", "E"),
];

/// The tool that this key stands for while parts of a page are pointed at.
pub fn tool_of(key: char) -> Option<Tool> {
    TOOLS.iter().find(|(.., k)| k.starts_with(key.to_ascii_uppercase())).map(|(tool, ..)| *tool)
}

/// Parts of a page are pointed at.
#[derive(Default)]
pub struct Marking {
    pub tool: Tool,
    /// Around all that is marked, on the page, and how much that is.
    at: Option<[f32; 4]>,
    count: usize,
    /// What is said about it.
    words: text_editor::Content,
    /// The browser was asked for it. `true`: the message goes along.
    taken: Option<bool>,
}

/// What was marked, on its way into a message.
#[derive(Clone, Debug)]
pub struct Kept {
    thread: String,
    quote: Quote,
    picture: Result<Attachment, String>,
    send: bool,
}

/// A color as a page writes it.
pub(super) fn css(color: Color) -> String {
    let [r, g, b, _] = color.into_rgba8();
    format!("rgb({r}, {g}, {b})")
}

/// Cuts what was marked out of the picture of the page, and keeps it among the files of messages.
/// `scale`: so many pixels of the picture are one of the page.
fn cut(marked: &Marked, scale: f32, dir: &Path) -> Result<Attachment, String> {
    let picture = image::load_from_memory_with_format(&marked.picture, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    let [x, y, width, height] = marked.cut((picture.width(), picture.height()), scale);
    let mut png = std::io::Cursor::new(vec![]);
    picture.crop_imm(x, y, width, height).write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    attachment::import_bytes("annotation.png", "image/png", png.get_ref(), dir).map_err(|e| format!("{e:#}"))
}

/// Where the card stands: beside what is marked, or under or over it, where the least of it is
/// beyond the page, and then on that (`positionCompactEditor`).
fn stands(card: Size, at: Rectangle, page: Rectangle) -> Point {
    let (right, under) = (at.x + at.width, at.y + at.height);
    let places = [(right + GAP, at.y), (at.x - card.width - GAP, at.y), (right - card.width, under + GAP), (right - card.width, at.y - card.height - GAP)];
    let beyond = |(x, y): &(f32, f32)| (page.x - x).max(0.0) + (page.y - y).max(0.0) + (x + card.width - page.x - page.width).max(0.0) + (y + card.height - page.y - page.height).max(0.0);
    let (x, y) = places.into_iter().min_by(|a, b| beyond(a).total_cmp(&beyond(b))).unwrap_or_default();
    let within = |at: f32, from: f32, room: f32, size: f32| at.min(from + room - size - GAP).max(from + GAP);
    Point::new(within(x, page.x, page.width, card.width), within(y, page.y, page.height, card.height))
}

impl Marking {
    pub(super) fn say(&mut self, action: text_editor::Action) {
        self.words.perform(action);
    }

    /// The browser can be asked for them.
    fn ready(&self) -> bool {
        self.count > 0 && self.taken.is_none()
    }

    /// How many lines the comment takes in the card.
    fn lines(&self) -> usize {
        self.words.lines().map(|line| line.text.chars().count().div_ceil(LINE).max(1)).sum::<usize>().clamp(1, LINES)
    }
}

impl Web {
    /// The page in sight whose parts are pointed at.
    pub fn marking(&self) -> Option<&Tab> {
        self.seen(|tab| tab.marks.is_some())
    }
}

impl App {
    /// Other parts of the page are marked now, or they are somewhere else.
    pub(super) fn marks_told(&mut self, id: u32, at: Option<[f32; 4]>, count: usize) -> Task<Msg> {
        let Some(marks) = self.web.get_mut(id).and_then(|tab| tab.marks.as_mut()) else { return Task::none() };
        let had = std::mem::replace(&mut marks.count, count);
        marks.at = at;
        // What is typed next is said about them. Without any the keys are those of the tools.
        match (had, count) {
            (0, 0) => Task::none(),
            (_, 0) => focus(page_view::id(id)),
            _ if had == 0 || page_view::focused() == Some(id) => focus(FIELD),
            _ => Task::none(),
        }
    }

    pub(super) fn marks_take(&mut self, id: u32, send: bool) {
        let Some(marks) = self.web.get_mut(id).and_then(|tab| tab.marks.as_mut()).filter(|marks| marks.ready()) else { return };
        marks.taken = Some(send);
        if let Some(browser) = self.web.browser() {
            browser.take_marks(id);
        }
    }

    /// The browser told what was marked: a picture of it is cut out for the message.
    pub(super) fn marks_there(&mut self, id: u32, marked: Option<Marked>) -> Task<Msg> {
        let Some(tab) = self.web.get_mut(id) else { return Task::none() };
        let Some(marks) = tab.marks.take() else { return Task::none() };
        let (thread, scale) = (tab.thread.clone(), tab.stage.view().map_or(1.0, |view| view.scale));
        let Some(marked) = marked else {
            self.say(Tone::Warn, "Nothing was attached", "The page did not tell what was marked. Try it again.");
            return Task::none();
        };
        // Where several agents work together it is for the one whose composer is on screen.
        let thread = self.active_thread.clone().filter(|_| self.term_thread() == Some(thread.as_str())).unwrap_or(thread);
        let (quote, send) = (marked.quote(&marks.words.text()), marks.taken == Some(true));
        let cut = async move { tokio::task::spawn_blocking(move || cut(&marked, scale, &attachment::dir())).await.unwrap_or_else(|e| Err(e.to_string())) };
        Task::perform(cut, move |picture| Msg::Web(WebMsg::Marked(Box::new(Kept { thread: thread.clone(), quote: quote.clone(), picture, send }))))
    }

    pub(super) fn marks_kept(&mut self, kept: Kept) -> Task<Msg> {
        let Kept { thread, quote, picture, send } = kept;
        if self.thread(&thread).is_none() {
            return Task::none();
        }
        let here = self.active_thread.as_ref() == Some(&thread);
        self.quotes_in_mut(&thread).push(quote);
        match picture {
            Ok(file) if here => self.attachments.push(file),
            Ok(file) => self.attachments_of.entry(thread).or_default().push(file),
            Err(why) => self.failed("The annotation was kept without the screenshot", why),
        }
        match here {
            true if send => self.update_inner(Msg::Send),
            true => focus(COMPOSER_ID),
            false => Task::none(),
        }
    }

    /// The card for what is said about the marks (the editor of `startAnnotation`).
    pub(crate) fn marks_layer<'a>(&'a self, t: Tokens) -> Option<El<'a>> {
        let tab = self.web.marking()?;
        let marks = tab.marks.as_ref().filter(|marks| marks.count > 0)?;
        let window = Rectangle::with_size(self.window);
        let (page, at) = (tab.stage.bounds()?.intersection(&window)?, tab.stage.place(marks.at?)?);
        let id = tab.id;
        let act = move |action| Msg::Web(WebMsg::Said(id, action));
        let line = t.s(20.0);
        let field = text_editor(&marks.words)
            .id(FIELD)
            .font(uifont::current())
            .placeholder("Describe the change\u{2026}")
            .on_action(act)
            .height(Length::Shrink)
            .min_height(t.s(32.0))
            .max_height(line * LINES as f32 + 12.0)
            .size(t.s(14.0))
            .line_height(iced::Pixels(line))
            .padding([6, 6])
            .key_binding(move |kp| {
                use iced::keyboard::{Key, key::Named};
                // Enter attaches, with Ctrl or ⌘ it sends too, and with Shift it is a new line.
                if matches!(kp.key, Key::Named(Named::Enter)) && !kp.modifiers.shift() && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    return Some(text_editor::Binding::Custom(Msg::Web(WebMsg::Do(id, Deed::Take(kp.modifiers.command())))));
                }
                text_editor::Binding::from_key_press(kp)
            })
            .style(move |_, _| text_editor::Style { background: Background::Color(Color::TRANSPARENT), border: Border::default(), placeholder: t.muted_foreground, value: t.foreground, selection: t.primary_subtle });
        let field = crate::fields::editor(field, "page-marks", &marks.words, act);
        let label = if marks.taken.is_some() { "Capturing\u{2026}" } else { "Attach" };
        let attach = ui::btn(label).large().primary().on_maybe(marks.ready().then_some(Msg::Web(WebMsg::Do(id, Deed::Take(false))))).el(t);
        let attach = ui::tip(t, attach, "Attach annotation and screenshot", Some("Enter"), Position::Bottom);
        let width = t.s(CARD_W).min(page.width - 2.0 * GAP);
        let card = container(row![container(field).width(Length::Fill), attach].spacing(8)).width(width).padding(7).style(ui::popover(t, RADIUS));
        let card = crate::anim::reveal(solid(crate::winter::frost(card, RADIUS)), t.popover, RADIUS).popover((0.0, 0.0));
        let place = stands(Size::new(width, line * marks.lines() as f32 + 28.0), at, page);
        Some(container(card).padding(Padding { top: place.y, left: place.x, ..Padding::ZERO }).into())
    }
}

/// The tools over the page, in its middle.
pub(crate) fn tools<'a>(t: Tokens, tab: &Tab, marks: &Marking) -> El<'a> {
    let id = tab.id;
    let bar = TOOLS.into_iter().map(|(tool, name, hint, key)| {
        let on = marks.tool == tool;
        let face = text(name).size(t.s(14.0)).font(uifont::medium()).color(if on { t.primary_text } else { t.foreground });
        let face = container(face).center_y(t.s(32.0)).padding([0, 10]);
        let face = crate::chat::quiet(face, Msg::Web(WebMsg::Do(id, Deed::Tool(tool))), t.accent, 6.0).selected(on, fade(t.primary, 0.1), None);
        ui::tip(t, face, hint, Some(key), Position::Bottom)
    });
    let bar = container(iced::widget::Row::with_children(bar).spacing(2).align_y(Alignment::Center)).padding(4).style(move |_| container::Style {
        shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.1), offset: Vector::new(0.0, 4.0), blur_radius: 8.0 },
        ..crate::view::surface(fade(t.popover, 0.95), t.border, 8.0)
    });
    container(solid(bar)).center_x(Length::Fill).padding(10).into()
}
