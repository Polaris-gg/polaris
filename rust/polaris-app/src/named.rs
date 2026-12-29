//! Files that a text names: in a reply, a plan or a Markdown file each is a chip that opens it
//! (`MarkdownFileLink` in `ChatMarkdown.tsx`). Which words name one is for
//! `polaris_core::file_links` to say.

use crate::app::*;
use crate::chips::{Chip, Press};
use crate::file_icons::file_icon;
use crate::file_menu::{FileMenu, Origin};
use crate::notes::Tone;
use crate::theme::{Tokens, edge, mix_pub, oklch};
use crate::ui::{self, fade};
use crate::uifont::{self, Wrapping, text};
use iced::advanced::text::{Highlight, LineHeight, Paragraph as _, Text};
use iced::widget::markdown::{self, Bullet, Item};
use iced::{Background, Border, Color, Font, Pixels, Point, Size, Task};
use polaris_core::file_links::{self, Named};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub type Span = iced::advanced::text::Span<'static, markdown::Uri>;

/// What tells files of one name in a text apart, by their paths.
pub type Apart = HashMap<String, String>;

#[derive(Clone, Debug)]
pub enum NamedMsg {
    /// The chip of a file, in a text whose paths begin at this folder.
    Press(Press, Named, PathBuf),
    /// Where that file is, if there is one, and where the pointer was.
    Found(Press, Named, PathBuf, Point, Option<PathBuf>),
}

// ------------------------------------------------------------------ the text

fn each_text<'a>(items: &'a [Item], f: &mut dyn FnMut(&'a markdown::Text)) {
    for item in items {
        match item {
            Item::Heading(_, text) | Item::Paragraph(text) => f(text),
            Item::Quote(items) => each_text(items, f),
            Item::List { bullets, .. } => {
                for bullet in bullets {
                    let (Bullet::Point { items } | Bullet::Task { items, .. }) = bullet;
                    each_text(items, f);
                }
            }
            Item::CodeBlock { .. } | Item::Image { .. } | Item::Rule | Item::Table { .. } => {}
        }
    }
}

/// The file that a span names: inline code does, or a link.
fn of(span: &Span) -> Option<Named> {
    match &span.link {
        Some(link) => file_links::of_link(link),
        None => span.highlight.and_then(|_| file_links::of_code(&span.text)),
    }
}

/// Tells the files of one name in a text apart. `cells`: those of its tables.
pub fn apart<'a>(content: &'a markdown::Content, cells: impl Iterator<Item = &'a markdown::Content>) -> Apart {
    let mut paths = vec![];
    // The looks make no difference here.
    let style = markdown::Style::from(&iced::Theme::Dark);
    let mut read = |text: &markdown::Text| paths.extend(text.spans(style).iter().filter_map(of).map(|named| named.path));
    each_text(content.items(), &mut read);
    cells.for_each(|cell| each_text(cell.items(), &mut read));
    file_links::apart(paths.iter().map(String::as_str))
}

/// How wide a no-break space is: the room for a chip's edges and picture is made of them.
pub(crate) fn blank(font: Font, size: f32) -> f32 {
    thread_local! {
        static KNOWN: RefCell<HashMap<(Font, u32), f32>> = RefCell::default();
    }
    let measured = || {
        let long = |content: &str| {
            let text = Text { content, bounds: Size::INFINITE, size: Pixels(size), line_height: 1.0.into(), font, align_x: Default::default(), align_y: iced::alignment::Vertical::Top, shaping: iced::advanced::text::Shaping::Advanced, wrapping: Wrapping::None };
            iced::advanced::graphics::text::Paragraph::with_text(text).min_width()
        };
        ((long(&format!("i{}i", "\u{a0}".repeat(20))) - long("ii")) / 20.0).max(1.0)
    };
    KNOWN.with(|known| *known.borrow_mut().entry((font, size.to_bits())).or_insert_with(measured))
}

/// The words of a chip as they are written: nothing in them is a place to break the line at.
fn whole(label: &str) -> String {
    let mut out = String::with_capacity(label.len() + 8);
    for c in label.chars() {
        match c {
            ' ' => out.push('\u{a0}'),
            c if c.is_alphanumeric() => out.push(c),
            c => out.extend([JOIN, c, JOIN]),
        }
    }
    out
}

/// A word joiner: no width, and no place to break the line at.
pub(crate) const JOIN: char = '\u{2060}';

/// `a` over `b`, `amount` of the one and the rest of the other (`color-mix`), which may be
/// see-through.
fn blend(a: Color, b: Color, amount: f32) -> Color {
    let (of_a, of_b) = (a.a * amount, b.a * (1.0 - amount));
    let all = of_a + of_b;
    let f = |a: f32, b: f32| if all > 0.0 { (a * of_a + b * of_b) / all } else { 0.0 };
    Color::from_rgba(f(a.r, b.r), f(a.g, b.g), f(a.b, b.b), all)
}

/// A chip for `span` of a text, and what that span is then. `size` and `line`: how large the text
/// is, and how high its lines are.
fn chip<'a>(t: Tokens, (size, line): (f32, f32), named: Named, copy: String, folder: &Path, apart: &Apart, span: usize) -> (Span, Chip<'a, Msg>) {
    // `text-[0.86em] h-[1.41em] px-[0.5em] gap-[0.33em] rounded-[0.5em]`, the icon 1.17em.
    let em = size * 0.86;
    let font = uifont::medium();
    let room = |width: f32| "\u{a0}".repeat((width / blank(font, em)).round().max(1.0) as usize);
    let label = named.label(apart.get(&named.path).map_or("", String::as_str));
    // `--context-chip-accent` of a mention.
    let accent = oklch(0.62, 0.11, 215.0);
    let face = |back: f32, line: f32| {
        let back = fade(accent, back);
        Highlight { background: Background::Color(back), border: Border { color: edge(back, blend(accent, t.border, line)), width: 1.0, radius: (em * 0.5).into() } }
    };
    let words = Span {
        text: format!("{}{}{}{JOIN}", room(em * (0.5 + 1.17 + 0.33)), whole(&label), room(em * 0.5)).into(),
        size: Some(Pixels(em)),
        line_height: Some(LineHeight::Absolute(Pixels(line))),
        font: Some(font),
        color: Some(mix_pub(t.foreground, accent, 0.22)),
        ..Span::default()
    };
    let full = folder.join(&named.path).components().collect::<PathBuf>().display().to_string();
    let place = [named.line, named.column].into_iter().flatten().map(|n| format!(":{n}")).collect::<String>();
    let tip = text(format!("{full}{place}")).size(t.s(12.0)).font(uifont::code_font()).color(t.foreground).wrapping(Wrapping::WordOrGlyph);
    let (icon, folder) = (file_icon(t, &named.path, em * 1.17), folder.to_owned());
    let chip = Chip {
        spans: span..span + 1,
        icon,
        side: em * 1.17,
        inset: em * 0.5,
        height: em * 1.41,
        faces: Some([face(0.11, 0.34), face(0.17, 0.48)]),
        copy: Some(copy),
        tip: ui::bubble(t, tip.into(), 640.0),
        on_press: Box::new(move |press| Msg::Named(NamedMsg::Press(press, named.clone(), folder.clone()))),
    };
    (words, chip)
}

/// The spans of a text with a chip for every file that they name, and for every link to the web.
/// `at`: the size of the text and the height of its lines; `files`: the folder where its paths
/// begin, unless there is none to look in.
pub fn chips<'a>(t: Tokens, at: (f32, f32), spans: Vec<Span>, files: Option<(&Path, &Apart)>) -> (Vec<Span>, Vec<Chip<'a, Msg>>) {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    let mut chips = vec![];
    let mut rest = spans.into_iter().peekable();
    while let Some(span) = rest.next() {
        let file = files.and_then(|files| Some((of(&span)?, files)));
        let web = span.link.clone().filter(|link| file.is_none() && !polaris_core::browser::host(link).is_empty());
        if file.is_none() && web.is_none() {
            out.push(span);
            continue;
        }
        let mut copy = span.text.to_string();
        let linked = span.link.is_some();
        let mut words = vec![span];
        if linked {
            // All that the link is around.
            while let Some(more) = rest.next_if(|next| next.link == words[0].link) {
                words.push(more);
            }
        }
        if let Some(url) = web {
            let (room, chip) = crate::web_links::chip(t, at, url, out.len(), words.len());
            out.push(room);
            out.append(&mut words);
            chips.push(chip);
        }
        let Some((named, (folder, apart))) = file else { continue };
        if linked {
            copy = named.written();
            if !named.is_named(&words.iter().map(|s| s.text.as_ref()).collect::<String>()) {
                // They say something of their own: the chip follows them.
                out.extend(words.into_iter().map(|s| Span { link: None, color: None, ..s }));
                out.push(Span::new(" "));
            }
        }
        let (words, chip) = chip(t, at, named, copy, folder, apart, out.len());
        out.push(words);
        chips.push(chip);
    }
    (out, chips)
}

// ------------------------------------------------------------------ the app

impl App {
    pub(crate) fn named_update(&mut self, msg: NamedMsg) -> Task<Msg> {
        match msg {
            NamedMsg::Press(press, named, folder) => {
                let dir = self.active_thread.as_deref().and_then(|id| self.thread_dir(id)).unwrap_or_else(|| folder.clone());
                let (look, at) = ((named.clone(), folder.clone()), self.cursor);
                let look = async move { tokio::task::spawn_blocking(move || look.0.look_for(&look.1, &dir)).await.ok().flatten() };
                Task::perform(look, move |found| Msg::Named(NamedMsg::Found(press, named.clone(), folder.clone(), at, found)))
            }
            NamedMsg::Found(Press::Right, named, folder, at, found) => {
                let path = found.unwrap_or_else(|| folder.join(&named.path));
                self.file_menu = Some(FileMenu::new(path, at, Origin::Text(named.place())));
                Task::none()
            }
            NamedMsg::Found(_, named, _, _, None) => {
                self.say(Tone::Error, "File not found", format!("{} is not in this project.", named.path));
                Task::none()
            }
            NamedMsg::Found(Press::Click, named, _, _, Some(path)) => self.open_file(path, named.line, true),
            NamedMsg::Found(Press::Command, named, _, _, Some(path)) => self.open_file_in_editor(path, named.place()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &str) -> (Vec<(String, bool)>, Vec<String>) {
        let t = Tokens::dark();
        let content = markdown::Content::parse(text);
        let apart = apart(&content, std::iter::empty());
        let mut spans = vec![];
        each_text(content.items(), &mut |text| spans.extend(text.spans(crate::chat::md_style(t)).iter().cloned()));
        let (spans, chips) = chips(t, (14.0, 22.75), spans, Some((Path::new("/w/p"), &apart)));
        let seen = |s: &Span| s.text.replace(JOIN, "").split_whitespace().collect::<Vec<_>>().join(" ");
        (spans.iter().enumerate().map(|(i, s)| (seen(s), chips.iter().any(|c| c.spans.contains(&i)))).collect(), chips.into_iter().filter_map(|c| c.copy).collect())
    }

    fn one(text: &str) -> Vec<(String, bool)> {
        all(text).0
    }

    #[test]
    fn a_file_in_inline_code_is_a_chip() {
        assert_eq!(one("See `src/queue.ts:12:5`, run `cargo test`."), [("See".into(), false), ("queue.ts · L12:C5".into(), true), (", run".into(), false), ("cargo test".into(), false), (".".into(), false)]);
        // What is copied is what was written.
        assert_eq!(all("`src/queue.ts:12`").1, ["src/queue.ts:12"]);
    }

    #[test]
    fn a_link_to_a_file_keeps_words_of_its_own() {
        assert_eq!(one("[queue.ts](src/queue.ts)"), [("queue.ts".into(), true)]);
        assert_eq!(one("[the **queue**](src/queue.ts#L3)"), [("the".into(), false), ("queue".into(), false), ("".into(), false), ("queue.ts · L3".into(), true)]);
        assert_eq!(all("[queue.ts](src/queue.ts)").1, ["src/queue.ts"]);
    }

    #[test]
    fn a_link_to_the_web_has_a_picture_before_its_words() {
        let all = |text: &str| all(text);
        // The room for the picture is a span of its own, and nothing is copied for it.
        assert_eq!(all("[the **docs**](https://harbor.dev/a.html) say"), (vec![("".into(), true), ("the".into(), true), ("docs".into(), true), ("say".into(), false)], vec![]));
        // Without a folder there are no files, but links there are.
        let spans = vec![Span::new("queue").link("src/queue.ts".to_owned()), Span::new("docs").link("https://harbor.dev".to_owned()), Span::new("mail").link("mailto:pier@harbor.dev".to_owned())];
        let (spans, chips) = chips(Tokens::dark(), (14.0, 22.75), spans, None);
        assert_eq!((spans.len(), chips.len(), chips[0].spans.clone()), (4, 1, 1..3));
        // The room is as wide as the picture with its margins.
        let room = &spans[1];
        let wide = room.text.chars().filter(|c| *c == '\u{a0}').count() as f32 * blank(uifont::current(), 14.0) * room.size.unwrap().0 / 14.0;
        assert!((wide - 20.3).abs() < 0.01, "{wide}");
    }

    #[test]
    fn files_of_one_name_say_where_they_are() {
        let chips: Vec<String> = one("- `src/a/mod.rs`\n- `src/b/mod.rs`\n- `lib.rs:1`").into_iter().filter(|(_, chip)| *chip).map(|(words, _)| words).collect();
        assert_eq!(chips, ["mod.rs · src/a", "mod.rs · src/b", "lib.rs · L1"]);
    }

    #[test]
    fn colors_mix_with_what_is_see_through() {
        let red = Color::from_rgb(1.0, 0.0, 0.0);
        assert_eq!(blend(red, Color::TRANSPARENT, 0.5), Color { a: 0.5, ..red });
        assert_eq!(blend(red, Color::WHITE, 0.0), Color::WHITE);
    }
}
