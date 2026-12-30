//! An icon of one's own for a thread or a project (`polaris/threadIcons/` and
//! `ProjectIconPickerDialog.tsx` in the Electron app): one of Lucide's, an emoji, or one or two
//! letters. A thread's stands before its title in the sidebar and on the dashboard, a project's
//! wherever its star would be.

use crate::app::*;
use crate::chat::quiet;
use crate::icons::{self, icon};
use crate::theme::{Tokens, oklch};
use crate::ui;
use crate::uifont::{self, text};
use crate::view::*;
use iced::widget::{Row, column, container, row, space};
use iced::{Alignment, Color, Length, Task};
use polaris_core::model::Thread;
use polaris_core::own_icon::{self, Hue, OwnIcon};
use std::borrow::Cow;

/// The search field, which has the keyboard when the dialog opens.
const SEARCH: &str = "own-icon-search";
const EMOJIS: [&str; 30] = [
    "💻", "🛠️", "🚀", "🤖", "✨", "⚡", "🌐", "📱", "🖥️", "⌨️", "⚙️", "🗄️", "☁️", "📦", "📚", "🧪", "🔒", "🎮", "🎵", "🎬", "🖼️", "🛍️", "🔥", "💡", "🧩", "📊", "🧠", "🦄", "🐙", "🌱",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Icons,
    Emoji,
    Letters,
}

/// What has an icon.
#[derive(Clone, Debug)]
pub enum Of {
    Thread(String),
    Project(String),
}

#[derive(Clone, Debug)]
pub enum IconMsg {
    Open(Of),
    Close,
    Mode(Mode),
    Color(Hue),
    Query(String),
    Name(&'static str),
    Emoji(&'static str),
    Paste(String),
    Letters(String),
    Save,
    Remove(Of),
}

/// The dialog, and what is picked in it.
pub struct Choosing {
    of: Of,
    mode: Mode,
    name: String,
    color: Hue,
    query: String,
    emoji: String,
    pasted: String,
    letters: String,
}

impl Choosing {
    /// `name`: of the thread or project, which suggests a color and letters.
    fn new(of: Of, name: &str, now: Option<&OwnIcon>) -> Choosing {
        let (color, letters) = own_icon::suggested(name);
        let mut choosing = Choosing { of, mode: Mode::Icons, name: "folder-code".into(), color, query: String::new(), emoji: EMOJIS[0].into(), pasted: String::new(), letters };
        match now.cloned() {
            None => {}
            Some(OwnIcon::Lucide { name, color }) => (choosing.name, choosing.color) = (name, color),
            Some(OwnIcon::Emoji { emoji }) => (choosing.mode, choosing.emoji) = (Mode::Emoji, emoji),
            Some(OwnIcon::Monogram { text, color }) => (choosing.mode, choosing.letters, choosing.color) = (Mode::Letters, text, color),
        }
        choosing
    }

    /// `None`: what is typed cannot be one.
    fn icon(&self) -> Option<OwnIcon> {
        let color = self.color;
        match self.mode {
            Mode::Icons => Some(OwnIcon::Lucide { name: self.name.clone(), color }),
            Mode::Emoji => Some(OwnIcon::Emoji { emoji: self.emoji.clone() }),
            Mode::Letters => own_icon::letters(&self.letters).map(|text| OwnIcon::Monogram { text, color }),
        }
    }
}

/// Tailwind's colors: as they are on the dark ground, as a dot to pick, and on the light ground.
fn shades(hue: Hue) -> [Color; 3] {
    let of = |dark: (f32, f32, f32), dot: (f32, f32, f32), light: (f32, f32, f32)| [dark, dot, light].map(|(l, c, h)| oklch(l, c, h));
    match hue {
        Hue::Gray => of((0.707, 0.022, 261.325), (0.551, 0.027, 264.364), (0.446, 0.03, 256.802)),
        Hue::Red => of((0.704, 0.191, 22.216), (0.637, 0.237, 25.331), (0.577, 0.245, 27.325)),
        Hue::Orange => of((0.75, 0.183, 55.934), (0.705, 0.213, 47.604), (0.646, 0.222, 41.116)),
        Hue::Amber => of((0.828, 0.189, 84.429), (0.769, 0.188, 70.08), (0.666, 0.179, 58.318)),
        Hue::Yellow => of((0.852, 0.199, 91.936), (0.795, 0.184, 86.047), (0.681, 0.162, 75.834)),
        Hue::Lime => of((0.841, 0.238, 128.85), (0.768, 0.233, 130.85), (0.648, 0.2, 131.684)),
        Hue::Green => of((0.792, 0.209, 151.711), (0.723, 0.219, 149.579), (0.627, 0.194, 149.214)),
        Hue::Emerald => of((0.765, 0.177, 163.223), (0.696, 0.17, 162.48), (0.596, 0.145, 163.225)),
        Hue::Teal => of((0.777, 0.152, 181.912), (0.704, 0.14, 182.503), (0.6, 0.118, 184.704)),
        Hue::Cyan => of((0.789, 0.154, 211.53), (0.715, 0.143, 215.221), (0.609, 0.126, 221.723)),
        Hue::Sky => of((0.746, 0.16, 232.661), (0.685, 0.169, 237.323), (0.588, 0.158, 241.966)),
        Hue::Blue => of((0.707, 0.165, 254.624), (0.623, 0.214, 259.815), (0.546, 0.245, 262.881)),
        Hue::Indigo => of((0.673, 0.182, 276.935), (0.585, 0.233, 277.117), (0.511, 0.262, 276.966)),
        Hue::Violet => of((0.702, 0.183, 293.541), (0.606, 0.25, 292.717), (0.541, 0.281, 293.009)),
        Hue::Purple => of((0.714, 0.203, 305.504), (0.627, 0.265, 303.9), (0.558, 0.288, 302.321)),
        Hue::Fuchsia => of((0.74, 0.238, 322.16), (0.667, 0.295, 322.15), (0.591, 0.293, 322.896)),
        Hue::Pink => of((0.718, 0.202, 349.761), (0.656, 0.241, 354.308), (0.592, 0.249, 0.584)),
        Hue::Rose => of((0.712, 0.194, 13.428), (0.645, 0.246, 16.439), (0.586, 0.253, 17.585)),
    }
}

fn ink(t: Tokens, hue: Hue) -> Color {
    let [dark, _, light] = shades(hue);
    if t.dark { dark } else { light }
}

/// Such an icon, `size` px large.
pub fn own<'a>(t: Tokens, own: &OwnIcon, size: f32) -> El<'a> {
    drawn(own, size, |hue| ink(t, hue))
}

/// The same without its color, in a row that steps back. An emoji keeps its own.
pub fn faded<'a>(t: Tokens, own: &OwnIcon, size: f32) -> El<'a> {
    drawn(own, size, |_| ui::fade(t.muted_foreground, 0.7))
}

fn drawn<'a>(own: &OwnIcon, size: f32, ink: impl Fn(Hue) -> Color) -> El<'a> {
    match own {
        OwnIcon::Lucide { name, color } => icon(name, size, ink(*color)).into(),
        OwnIcon::Emoji { emoji } => container(text(emoji.clone()).size(size * 0.8).line_height(1.0)).center(size).into(),
        OwnIcon::Monogram { text: letters, color } => {
            let ink = ink(*color);
            let font = iced::Font { weight: iced::font::Weight::Bold, ..uifont::code_font() };
            container(text(letters.clone()).size(size * 0.52).line_height(1.0).font(font).color(ink)).center(size).style(move |_| surface(ui::fade(ink, 0.14), Color::TRANSPARENT, size * 0.25)).into()
        }
    }
}

impl App {
    fn set_icon(&mut self, of: &Of, icon: Option<OwnIcon>) {
        let place = match of {
            Of::Thread(id) => self.store.thread_mut(id).map(|th| &mut th.icon),
            Of::Project(id) => self.store.project_mut(id).map(|p| &mut p.icon),
        };
        if let Some(place) = place {
            *place = icon;
            self.persist();
        }
    }

    pub(crate) fn icon_update(&mut self, msg: IconMsg) -> Task<Msg> {
        (self.thread_menu, self.menu) = (None, None);
        match msg {
            IconMsg::Open(of) => {
                let now = match &of {
                    Of::Thread(id) => self.thread(id).map(|th| (&th.title, &th.icon)),
                    Of::Project(id) => self.project(id).map(|p| (&p.name, &p.icon)),
                };
                self.choosing = now.map(|(name, icon)| Choosing::new(of.clone(), name, icon.as_ref()));
                return Task::none();
            }
            IconMsg::Remove(of) => {
                self.set_icon(&of, None);
                return Task::none();
            }
            _ => {}
        }
        let Some(choosing) = &mut self.choosing else { return Task::none() };
        match msg {
            IconMsg::Mode(mode) => choosing.mode = mode,
            IconMsg::Color(hue) => choosing.color = hue,
            IconMsg::Query(query) => choosing.query = query,
            IconMsg::Name(name) => choosing.name = name.into(),
            IconMsg::Emoji(emoji) => choosing.emoji = emoji.into(),
            IconMsg::Paste(typed) => {
                if let Some(emoji) = own_icon::first_emoji(&typed) {
                    choosing.emoji = emoji;
                }
                choosing.pasted = typed;
            }
            IconMsg::Letters(letters) => choosing.letters = letters,
            IconMsg::Save => {
                if let Some(icon) = choosing.icon() {
                    let of = choosing.of.clone();
                    self.choosing = None;
                    self.set_icon(&of, Some(icon));
                }
            }
            IconMsg::Close | IconMsg::Open(_) | IconMsg::Remove(_) => self.choosing = None,
        }
        Task::none()
    }

    pub(crate) fn icon_overlay<'a>(&self, t: Tokens, c: &'a Choosing) -> El<'a> {
        let say = |msg: IconMsg| Msg::Icon(msg);
        let modes = [("Icons", Mode::Icons), ("Emoji", Mode::Emoji), ("Monogram", Mode::Letters)];
        let mut body = column![ui::segments(t, modes.map(|(label, mode)| (Cow::from(label), None, c.mode == mode, Some(say(IconMsg::Mode(mode))))))].spacing(14);
        let label = |words: &'static str| text(words).size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground);
        if c.mode != Mode::Emoji {
            let dots = Hue::ALL.map(|hue| {
                let [_, dot, _] = shades(hue);
                let dot = container(space()).center(t.s(16.0)).style(move |_| surface(dot, Color::TRANSPARENT, 99.0));
                let edge = if c.color == hue { ui::fade(t.foreground, 0.64) } else { Color::TRANSPARENT };
                let ring = container(dot).center(t.s(24.0)).style(move |_| surface(Color::TRANSPARENT, edge, 99.0));
                quiet(ring, say(IconMsg::Color(hue)), Color::TRANSPARENT, 99.0).into()
            });
            body = body.push(column![label("Color"), Row::with_children(dots).spacing(6).wrap().vertical_spacing(6)].spacing(8));
        }
        // A field of ten columns.
        let cell = |face: El<'a>, on: bool, msg: IconMsg| -> El<'a> { quiet(container(face).center(t.s(CELL)), say(msg), t.accent, 8.0).selected(on, t.accent, Some(t.border)).into() };
        let field = |cells: Vec<El<'a>>, key: u64| container(smooth_fit(t, Row::with_children(cells).spacing(4).wrap().vertical_spacing(4), key)).max_height(t.s(256.0));
        let style = move |_: &iced::Theme, status| input_style(t, status);
        body = match c.mode {
            Mode::Icons => {
                let found = icons::named(&c.query);
                let none = found.is_empty();
                let cells = found.into_iter().map(|name| cell(icon(name, t.s(20.0), ink(t, c.color)).into(), c.name == name, IconMsg::Name(name))).collect();
                let search = crate::fields::input("Search all Lucide icons", &c.query, move |query| Msg::Icon(IconMsg::Query(query)), |i| i.id(SEARCH).font(uifont::current()).size(t.s(14.0)).padding([7, 10]).style(style));
                let search = body.push(search);
                if none { search.push(container(text("No icons found.").size(t.s(14.0)).color(t.muted_foreground)).center_x(Length::Fill).padding([32, 0])) } else { search.push(field(cells, 47)) }
            }
            Mode::Emoji => {
                let cells = EMOJIS.into_iter().map(|emoji| cell(text(emoji).size(t.s(20.0)).line_height(1.0).into(), c.emoji == emoji, IconMsg::Emoji(emoji))).collect();
                let paste = crate::fields::input("Paste an emoji", &c.pasted, move |typed| Msg::Icon(IconMsg::Paste(typed)), |i| i.font(uifont::current()).size(t.s(14.0)).padding([7, 10]).style(style));
                let chosen = own(t, &OwnIcon::Emoji { emoji: c.emoji.clone() }, t.s(32.0));
                body.push(field(cells, 48)).push(column![label("Or paste any emoji"), row![chosen, paste].spacing(8).align_y(Alignment::Center)].spacing(8))
            }
            Mode::Letters => {
                let shown = c.icon().unwrap_or_else(|| OwnIcon::Monogram { text: "?".into(), color: c.color });
                let letters = crate::fields::input("Letters", &c.letters, move |letters| Msg::Icon(IconMsg::Letters(letters)), |i| i.font(uifont::current()).size(t.s(14.0)).padding([7, 10]).on_submit(Msg::Icon(IconMsg::Save)).style(style));
                let words = column![label("Letters"), letters, text("One or two letters or numbers.").size(t.s(12.0)).color(t.muted_foreground)].spacing(6);
                body.push(row![own(t, &shown, t.s(48.0)), words].spacing(16).align_y(Alignment::Center))
            }
        };
        let buttons = vec![
            ui::btn("Cancel").on(say(IconMsg::Close)).el(t),
            ui::btn("Save icon").primary().on_maybe(c.icon().map(|_| say(IconMsg::Save))).el(t),
        ];
        let (title, note) = match &c.of {
            Of::Thread(_) => ("Choose thread icon", "Shown before the thread's title in the sidebar and on the dashboard."),
            Of::Project(_) => ("Choose project icon", "Shown in place of the project's star."),
        };
        let card = ui::dialog(t, 512.0, title, note, Some(body.into()), buttons);
        ui::over(t, card, say(IconMsg::Close))
    }
}

/// A thread's title, after the thread's own icon where it has one.
pub fn before<'a>(t: Tokens, th: &Thread, title: El<'a>, size: f32, gap: f32) -> El<'a> {
    match &th.icon {
        None => title,
        Some(icon) => row![own(t, icon, size), title].spacing(gap).align_y(Alignment::Center).into(),
    }
}

pub fn focus_search() -> Task<Msg> {
    iced::widget::operation::focus(SEARCH)
}

/// One icon to pick.
const CELL: f32 = 42.0;

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::model::{Message, ProviderKind};

    #[test]
    fn a_thread_gets_an_icon_of_its_own() {
        crate::alone::run("own_icons::tests::in_the_app");
    }

    #[ignore = "a_thread_gets_an_icon_of_its_own runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let (mut app, _) = App::new();
        let project = app.store.add_project(&dir).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        let th = app.store.thread_mut(&id).unwrap();
        th.title = "Sync offline edits".into();
        th.messages.push(Message::User { text: "sync them".into(), attachments: vec![], at: None, steer: false });
        let tell = |app: &mut App, msg: IconMsg| drop(app.update(Msg::Icon(msg)));
        let icon = |app: &App| app.thread(&id).unwrap().icon.clone();

        // Escape leaves the thread as it was.
        tell(&mut app, IconMsg::Open(Of::Thread(id.clone())));
        assert!(app.modal_open());
        tell(&mut app, IconMsg::Name("anchor"));
        drop(app.update(Msg::Escape));
        assert_eq!((icon(&app), app.choosing.is_none()), (None, true));

        tell(&mut app, IconMsg::Open(Of::Thread(id.clone())));
        tell(&mut app, IconMsg::Name("anchor"));
        tell(&mut app, IconMsg::Color(Hue::Teal));
        tell(&mut app, IconMsg::Save);
        assert_eq!(icon(&app), Some(OwnIcon::Lucide { name: "anchor".into(), color: Hue::Teal }));

        // It opens with what the thread has. The title says which letters are there at first.
        tell(&mut app, IconMsg::Open(Of::Thread(id.clone())));
        let now = app.choosing.as_ref().unwrap();
        assert_eq!((now.name.as_str(), now.color, now.letters.as_str()), ("anchor", Hue::Teal, "SE"));
        tell(&mut app, IconMsg::Mode(Mode::Letters));
        tell(&mut app, IconMsg::Letters("three".into()));
        tell(&mut app, IconMsg::Save);
        assert!(app.choosing.is_some(), "too many letters");
        tell(&mut app, IconMsg::Mode(Mode::Emoji));
        tell(&mut app, IconMsg::Paste("🐙 and more".into()));
        tell(&mut app, IconMsg::Save);
        assert_eq!(icon(&app), Some(OwnIcon::Emoji { emoji: "🐙".into() }));

        app.store.save().unwrap();
        let (mut again, _) = App::new();
        assert_eq!(icon(&again), icon(&app), "after a restart");
        tell(&mut again, IconMsg::Remove(Of::Thread(id.clone())));
        assert_eq!(icon(&again), None);

        // A project's stands in place of its star.
        let of = |app: &App| app.project(&project).unwrap().icon.clone();
        drop(again.update(Msg::OpenMenu(project.clone())));
        tell(&mut again, IconMsg::Open(Of::Project(project.clone())));
        assert!(again.menu.is_none() && again.modal_open());
        tell(&mut again, IconMsg::Name("anchor"));
        tell(&mut again, IconMsg::Save);
        assert!(matches!(of(&again), Some(OwnIcon::Lucide { name, .. }) if name == "anchor"));
        assert_eq!(icon(&again), None, "the thread's is its own");
        again.store.save().unwrap();
        let (mut later, _) = App::new();
        assert_eq!(of(&later), of(&again), "after a restart");
        tell(&mut later, IconMsg::Remove(Of::Project(project.clone())));
        assert_eq!(of(&later), None);
    }
}
