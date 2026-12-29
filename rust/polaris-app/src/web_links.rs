//! Links to the web in a text (`MarkdownAnchor` and `MarkdownExternalLinkContent` in
//! `ChatMarkdown.tsx`). An address that stands there as it is is one too. Each has a picture before
//! its words, tells its address, and has a menu by right-click (`externalLinkContextMenu.ts`).

use crate::app::*;
use crate::chips::{Chip, Press};
use crate::icons::icon;
use crate::named::{JOIN, Span, blank};
use crate::theme::Tokens;
use crate::ui;
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::advanced::text::LineHeight;
use iced::{Color, Pixels, Point, Size, Task};
use polaris_core::addresses::addresses;
use polaris_core::browser;

pub struct LinkMenu {
    url: String,
    at: Point,
}

#[derive(Debug, Clone)]
pub enum WebLinkMsg {
    /// Right-click on a link.
    Menu(String),
    Close,
    /// Opens it in a tab beside the chat.
    Inside,
    /// Opens it in the system's browser.
    Outside,
    Copy,
}

// ------------------------------------------------------------------ the text

/// Makes links, in this color, of the addresses that stand in a text as they are.
pub fn found(spans: Vec<Span>, ink: Color) -> Vec<Span> {
    let plain = |span: &Span| span.link.is_none() && span.highlight.is_none();
    // The parser cuts a text where a mark could stand, so an address may be in several pieces.
    let alike = |a: &Span, b: &Span| plain(a) && (a.font, a.color, a.size, a.line_height, a.underline, a.strikethrough) == (b.font, b.color, b.size, b.line_height, b.underline, b.strikethrough);
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    let mut rest = spans.into_iter().peekable();
    while let Some(first) = rest.next() {
        if !plain(&first) {
            out.push(first);
            continue;
        }
        let mut run = vec![first];
        while let Some(next) = rest.next_if(|next| alike(next, &run[0])) {
            run.push(next);
        }
        let words: String = run.iter().map(|span| span.text.as_ref()).collect();
        // Where the look changes, there was a mark.
        let found = addresses(&words, (!out.is_empty()).then_some('*'));
        if found.is_empty() {
            out.append(&mut run);
            continue;
        }
        let part = |words: &str| Span { text: words.to_owned().into(), ..run[0].clone() };
        let mut done = 0;
        for (at, url) in found {
            if at.start > done {
                out.push(part(&words[done..at.start]));
            }
            done = at.end;
            out.push(Span { link: Some(url), color: Some(ink), ..part(&words[at]) });
        }
        if done < words.len() {
            out.push(part(&words[done..]));
        }
    }
    out
}

/// The mark of a site that has one here, or a globe. A site's own picture would have to be asked
/// for, and a link in a reply asks for nothing before it is pressed.
fn mark(url: &str) -> &'static str {
    let host = browser::host(url).split(':').next().unwrap_or_default().to_ascii_lowercase();
    if host == "github.com" || host.ends_with(".github.com") { "github" } else { "globe" }
}

/// A link of the web whose words are the next `words` spans after the one at `from`: that span,
/// which is the room for its picture, and what it does. `size` and `line`: how large the text is,
/// and how high its lines are.
pub fn chip<'a>(t: Tokens, (size, line): (f32, f32), url: String, from: usize, words: usize) -> (Span, Chip<'a, Msg>) {
    // `ms-[0.25em] me-[0.2em] size-[14px]`, made of blanks that are together just as wide.
    let side = t.s(14.0);
    let font = uifont::current();
    let width = side + size * 0.45;
    let blanks = (width / blank(font, size)).ceil().max(1.0);
    let room = Span {
        text: format!("{}{JOIN}", "\u{a0}".repeat(blanks as usize)).into(),
        size: Some(Pixels(size * width / (blanks * blank(font, size)))),
        line_height: Some(LineHeight::Absolute(Pixels(line))),
        font: Some(font),
        ..Span::default()
    };
    let tip = text(url.clone()).size(t.s(12.0)).color(t.foreground).wrapping(Wrapping::WordOrGlyph);
    let chip = Chip {
        spans: from..from + 1 + words,
        icon: icon(mark(&url), side, t.primary_text),
        side,
        inset: size * 0.25,
        height: size * 1.3,
        faces: None,
        copy: None,
        tip: ui::bubble(t, tip.into(), 640.0),
        on_press: Box::new(move |press| match press {
            Press::Click | Press::Command => Msg::LinkClicked(url.clone()),
            Press::Right => Msg::WebLink(WebLinkMsg::Menu(url.clone())),
        }),
    };
    (room, chip)
}

// ------------------------------------------------------------------ the menu

impl App {
    pub(crate) fn web_link_update(&mut self, msg: WebLinkMsg) -> Task<Msg> {
        if let WebLinkMsg::Menu(url) = msg {
            self.link_menu = Some(LinkMenu { url, at: self.cursor });
            return Task::none();
        }
        let Some(LinkMenu { url, .. }) = self.link_menu.take() else { return Task::none() };
        match msg {
            WebLinkMsg::Inside => self.web_open(url),
            WebLinkMsg::Outside => self.open_link(url, true),
            WebLinkMsg::Copy => self.copied("Link", url),
            WebLinkMsg::Menu(_) | WebLinkMsg::Close => Task::none(),
        }
    }

    pub(crate) fn link_menu_overlay<'a>(&'a self, t: Tokens, menu: &'a LinkMenu) -> El<'a> {
        let row = |words: &'a str, icon: &'a str, msg: WebLinkMsg| ui::item(words).icon(icon).on(Msg::WebLink(msg)).el(t);
        let mut rows = vec![row("Open in system browser", "external-link", WebLinkMsg::Outside), row("Copy link", "copy", WebLinkMsg::Copy)];
        if self.page == Page::Chat && self.term_thread().is_some() && self.web_works() {
            rows.insert(0, row("Open in integrated browser", "globe", WebLinkMsg::Inside));
        }
        let (width, height) = (236.0, rows.len() as f32 * ui::CONTROL + 10.0);
        ui::floating(t, self.window, ui::menu(t, width, rows), menu.at, Size::new(t.s(width), t.s(height)), Msg::WebLink(WebLinkMsg::Close))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::markdown::{Content, Item};

    /// The pieces of a paragraph, with what each links to.
    fn all(markdown: &str) -> Vec<(String, Option<String>)> {
        let content = Content::parse(markdown);
        let [Item::Paragraph(text)] = content.items() else { panic!("one paragraph") };
        let spans = text.spans(crate::chat::md_style(Tokens::dark())).to_vec();
        found(spans, Color::WHITE).into_iter().map(|span| (span.text.to_string(), span.link)).collect()
    }

    /// The links alone.
    fn links(markdown: &str) -> Vec<String> {
        all(markdown).into_iter().filter_map(|(_, link)| link).collect()
    }

    #[test]
    fn a_plain_address_is_a_link() {
        let link = |url: &str| (url.to_owned(), Some(url.to_owned()));
        let words = |words: &str| (words.to_owned(), None);
        assert_eq!(all("It runs at http://localhost:4173/ now."), [words("It runs at "), link("http://localhost:4173/"), words(" now.")]);
        // One that the parser cuts to pieces, at the end of a line.
        assert_eq!(all("See https://a.example/my_file_name.md\nor not."), [words("See "), link("https://a.example/my_file_name.md"), words(" or not.")]);
        // In bold words it is bold.
        assert_eq!(links("**https://a.example** and **see www.b.example**"), ["https://a.example", "http://www.b.example"]);
    }

    #[test]
    fn code_and_links_stay_what_they_are() {
        assert_eq!(links("Run `curl http://localhost:4173/`."), Vec::<String>::new());
        assert_eq!(links("[the http://a.example page](https://b.example)"), ["https://b.example"]);
        assert_eq!(links("<https://a.example/x>"), ["https://a.example/x"]);
    }

    #[test]
    fn a_link_has_the_mark_of_its_site() {
        assert_eq!(["https://github.com/a/b", "https://gist.GitHub.com", "http://github.com:80/"].map(mark), ["github"; 3]);
        assert_eq!(["https://notgithub.com", "http://localhost:4173/github.com", "https://github.com.example"].map(mark), ["globe"; 3]);
        assert!(["github", "globe", "external-link", "copy"].into_iter().all(crate::icons::known));
    }
}
