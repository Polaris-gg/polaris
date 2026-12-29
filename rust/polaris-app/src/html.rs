//! HTML in Markdown. iced's Markdown leaves all of it out, and a block of it with its words: `a<br>b`
//! would read "ab", and nothing would be left of a `<details>`. So a text is read here first, and
//! its HTML becomes Markdown, as far as that says the same.

use crate::named::Span;
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::borrow::Cow;

/// A line's end inside of a paragraph, a heading or a cell, for which Markdown has no sign that
/// could stand in all of them: Unicode's own. [`broken`] breaks the line there.
pub const BREAK: char = '\u{2028}';

/// A text without its HTML.
pub fn read(text: &str) -> Cow<'_, str> {
    if !text.contains('<') {
        return text.into();
    }
    // As iced reads it.
    let options = Options::ENABLE_YAML_STYLE_METADATA_BLOCKS | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS | Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut block = Block::default();
    let mut out = String::new();
    let mut done = 0;
    for (event, at) in Parser::new_ext(text, options).into_offset_iter() {
        let words = match event {
            Event::Start(Tag::HtmlBlock) => {
                block = Block::default();
                continue;
            }
            Event::Html(line) => block.words(&line),
            Event::InlineHtml(tag) => match name(tag.trim_matches(['<', '>'])) {
                (_, "br") => BREAK.to_string(),
                (_, "img") => picture(&tag),
                _ => continue,
            },
            _ => continue,
        };
        out.push_str(&text[done..at.start]);
        out.push_str(&words);
        done = at.end;
    }
    if done == 0 { text.into() } else { (out + &text[done..]).into() }
}

/// What is known of a block of HTML while its lines are read.
#[derive(Default)]
struct Block {
    /// What ends the part that is not to be seen.
    hidden: Option<&'static str>,
    /// It had words already.
    said: bool,
}

impl Block {
    /// The words of its next line, as Markdown.
    fn words(&mut self, line: &str) -> String {
        let (line, end) = line.split_at(line.trim_end_matches(['\r', '\n']).len());
        let mut out = String::new();
        let mut rest = line;
        while !rest.is_empty() {
            if let Some(end) = self.hidden {
                let Some(at) = rest.to_ascii_lowercase().find(end) else { break };
                (rest, self.hidden) = (&rest[at + end.len()..], None);
                continue;
            }
            let Some(at) = rest.find('<') else {
                out.push_str(rest);
                break;
            };
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            if rest.starts_with("<!--") {
                self.hidden = Some("-->");
                continue;
            }
            let Some(end) = rest.find('>') else {
                // The tag ends on another line.
                self.hidden = Some(">");
                break;
            };
            let tag = &rest[1..end];
            rest = &rest[end + 1..];
            match name(tag) {
                (false, "script") => self.hidden = Some("</script>"),
                (false, "style") => self.hidden = Some("</style>"),
                (false, "li") => out.push_str("- "),
                (false, h @ ("h1" | "h2" | "h3" | "h4" | "h5" | "h6")) => out.push_str(&format!("{} ", "#".repeat(usize::from(h.as_bytes()[1] - b'0')))),
                (false, "hr") => out.push_str("* * *"),
                (_, "img") => out.push_str(&picture(tag)),
                (true, "td" | "th") => out.push_str("  "),
                (_, "br") | (true, "p" | "div" | "tr" | "summary" | "dt" | "dd" | "pre") => out.push(BREAK),
                _ => {}
            }
        }
        let words = out.trim_matches([' ', '\t']);
        let first = !self.said && words.contains(|c| c != BREAK);
        self.said |= first;
        // Without an empty line between them, a paragraph before the block would go on with it.
        let apart = first && !["#", "- ", "* * *"].iter().any(|s| words.starts_with(s));
        format!("{}{words}{end}", if apart { String::from(BREAK) } else { String::new() })
    }
}

/// Whether a tag closes something, and its name. `tag`: without the brackets.
fn name(tag: &str) -> (bool, &str) {
    let closes = tag.starts_with('/');
    let tag = tag.trim_start_matches('/');
    let name = &tag[..tag.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(tag.len())];
    // The ones that are looked for, in any case.
    const NAMES: [&str; 21] = ["br", "img", "script", "style", "li", "h1", "h2", "h3", "h4", "h5", "h6", "hr", "td", "th", "p", "div", "tr", "summary", "dt", "dd", "pre"];
    (closes, NAMES.into_iter().find(|known| known.eq_ignore_ascii_case(name)).unwrap_or(name))
}

/// A picture as Markdown writes it.
fn picture(tag: &str) -> String {
    match attribute(tag, "src") {
        Some(src) => format!("![{}](<{}>)", attribute(tag, "alt").unwrap_or_default().replace(['[', ']'], ""), src.replace(['<', '>'], "")),
        None => String::new(),
    }
}

/// What a tag says for this name.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let at = lower.match_indices(name).find(|(at, _)| lower[..*at].ends_with(char::is_whitespace) && lower[at + name.len()..].trim_start().starts_with('='))?.0;
    let value = tag[at + name.len()..].trim_start().strip_prefix('=')?.trim_start();
    match value.chars().next()? {
        quote @ ('"' | '\'') => value[1..].split(quote).next(),
        _ => value.split([' ', '\t', '>']).next(),
    }
}

/// Breaks the lines of a text where [`BREAK`] says so. Blanks at the beginning of a line are none
/// of it, and neither are breaks at the ends of the text.
pub fn broken(spans: Vec<Span>) -> Vec<Span> {
    if !spans.iter().any(|span| span.text.contains(BREAK)) {
        return spans;
    }
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    // How many breaks came last, and whether there were words before them.
    let (mut breaks, mut said) = (0, false);
    for mut span in spans {
        let mut words = String::new();
        for (k, part) in span.text.split(BREAK).enumerate() {
            breaks += usize::from(k > 0);
            let part = if (breaks > 0 || !said) && span.highlight.is_none() { part.trim_start_matches([' ', '\t']) } else { part };
            if part.is_empty() {
                continue;
            }
            if said {
                // No more than one empty line.
                words.extend(std::iter::repeat_n('\n', breaks.min(2)));
            }
            words.push_str(part);
            (breaks, said) = (0, true);
        }
        if !words.is_empty() {
            span.text = words.into();
            out.push(span);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::markdown::{Content, Item, Style};

    /// What the paragraphs, headings and list items of a text show, one after the other.
    fn shown(text: &str) -> Vec<String> {
        fn each(items: &[Item], out: &mut Vec<String>) {
            for item in items {
                match item {
                    Item::Paragraph(text) | Item::Heading(_, text) => out.push(broken(text.spans(Style::from(&iced::Theme::Dark)).to_vec()).iter().map(|span| span.text.as_ref()).collect()),
                    Item::List { bullets, .. } => bullets.iter().for_each(|bullet| {
                        let (iced::widget::markdown::Bullet::Point { items } | iced::widget::markdown::Bullet::Task { items, .. }) = bullet;
                        each(items, out);
                    }),
                    Item::Quote(items) => each(items, out),
                    Item::Image { url, .. } => out.push(format!("picture {url}")),
                    Item::CodeBlock { code, .. } => out.push(format!("code {code}")),
                    _ => {}
                }
            }
        }
        let mut out = vec![];
        each(Content::parse(&read(text)).items(), &mut out);
        out
    }

    #[test]
    fn a_br_breaks_the_line() {
        assert_eq!(shown("one<br>two <BR/> three<br />\nfour"), ["one\ntwo \nthree\nfour"]);
        // Also where Markdown would begin something else on a new line, and in a heading.
        assert_eq!(shown("one<br>- two"), ["one\n- two"]);
        assert_eq!(shown("# one<br>two\n\n> three<br>four"), ["one\ntwo", "three\nfour"]);
        // An empty line between them, none at the ends.
        assert_eq!(shown("<b>one</b><br><br><br>two<br>"), ["one\n\ntwo"]);
        // Code says what it says.
        assert_eq!(shown("`a<br>b`\n\n```html\na<br>b\n```"), ["a<br>b", "code a<br>b\n"]);
        assert!(matches!(read("`a<br>b` and a < b"), Cow::Borrowed(_)));
    }

    #[test]
    fn a_block_of_html_keeps_its_words() {
        assert_eq!(shown("<details>\n<summary>Logs</summary>\n\nAll **fine**.\n\n</details>"), ["Logs", "All fine."]);
        assert_eq!(shown("Before\n<p align=\"center\">\n    Harbor<br>\n    at night\n</p>\nafter"), ["Before\nHarbor\nat night\nafter"]);
        assert_eq!(shown("<h2>Boats</h2>\n<ul>\n    <li>One</li>\n    <li>Two</li>\n</ul>"), ["Boats", "One", "Two"]);
        assert_eq!(shown("> <div>quoted</div>\n> more"), ["quoted\nmore"]);
        // What a page does not show either.
        assert_eq!(shown("<!-- a note\nover two lines --> seen\n\n<style>\np { color: red }\n</style>\n\n<div\n  class=\"x\">words</div>"), ["seen", "words"]);
    }

    #[test]
    fn a_picture_is_markdowns_own() {
        assert_eq!(shown("<p>\n  <img alt=\"The [pier]\" src=\"docs/pier 1.png\" width=300>\n</p>"), ["picture docs/pier 1.png"]);
        assert_eq!(picture("<img src='a.png' alt=pier>"), "![pier](<a.png>)");
        assert_eq!(attribute("img data-src=\"x\" SRC = y>", "src"), Some("y"));
        assert_eq!(picture("img alt=\"none\""), "");
    }

    #[test]
    fn a_cell_has_lines() {
        let table = crate::mdtable::tables(&read("| Boat | Berth |\n|---|---|\n| Kestrel<br>Heron | 7 |\n"), vec![]);
        assert_eq!(table[0].csv(), "Boat,Berth\n\"Kestrel\nHeron\",7");
    }
}
