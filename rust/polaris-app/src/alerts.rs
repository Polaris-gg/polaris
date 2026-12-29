//! GitHub's alerts (`markdown-github-alerts.ts` in the Electron app): a quote whose first line says
//! nothing but `[!NOTE]`, or another of the kinds, has that as its title, and words like any others.

use crate::named::Span;
use crate::theme::{Tokens, oklch};
use iced::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alert {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl Alert {
    const ALL: [Alert; 5] = [Alert::Note, Alert::Tip, Alert::Important, Alert::Warning, Alert::Caution];

    pub fn title(self) -> &'static str {
        match self {
            Alert::Note => "Note",
            Alert::Tip => "Tip",
            Alert::Important => "Important",
            Alert::Warning => "Warning",
            Alert::Caution => "Caution",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Alert::Note => "info",
            Alert::Tip => "lightbulb",
            Alert::Important => "message-square-warning",
            Alert::Warning => "triangle-alert",
            Alert::Caution => "octagon-alert",
        }
    }

    /// The colors of its title and of the line at its left (Tailwind's blue, emerald, purple,
    /// amber and red).
    pub fn inks(self, t: Tokens) -> (Color, Color) {
        let of = |(l, c, h): (f32, f32, f32)| oklch(l, c, h);
        let (on_light, on_dark, line) = match self {
            Alert::Note => ((0.546, 0.245, 262.881), (0.707, 0.165, 254.624), (0.623, 0.214, 259.815)),
            Alert::Tip => ((0.596, 0.145, 163.225), (0.765, 0.177, 163.223), (0.696, 0.17, 162.48)),
            Alert::Important => ((0.558, 0.288, 302.321), (0.714, 0.203, 305.504), (0.627, 0.265, 303.9)),
            Alert::Warning => ((0.666, 0.179, 58.318), (0.769, 0.188, 70.08), (0.769, 0.188, 70.08)),
            Alert::Caution => ((0.577, 0.245, 27.325), (0.704, 0.191, 22.216), (0.637, 0.237, 25.331)),
        };
        (of(if t.dark { on_dark } else { on_light }), Color { a: 0.7, ..of(line) })
    }
}

/// The alert that a quote is, by the spans of its first paragraph, and how many of them say so.
pub fn of(spans: &[Span]) -> Option<(Alert, usize)> {
    // The end of a line is a span of its own, and what is in brackets several.
    let end = spans.iter().position(|span| matches!(span.text.as_ref(), " " | "\n"));
    let line: String = spans[..end.unwrap_or(spans.len())].iter().map(|span| span.text.as_ref()).collect();
    let name = line.trim_end().strip_prefix("[!")?.strip_suffix(']')?;
    let alert = Alert::ALL.into_iter().find(|alert| alert.title().eq_ignore_ascii_case(name))?;
    Some((alert, end.map_or(spans.len(), |end| end + 1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::markdown::{Content, Item};

    /// What a quote is, and what its first paragraph still says.
    fn read(markdown: &str) -> (Option<Alert>, String) {
        let content = Content::parse(markdown);
        let Some(Item::Quote(items)) = content.items().first() else { panic!("a quote") };
        let Some(Item::Paragraph(text)) = items.first() else { panic!("a paragraph") };
        let spans = text.spans(crate::chat::md_style(Tokens::dark()));
        let alert = of(&spans);
        (alert.map(|(alert, _)| alert), spans[alert.map_or(0, |(_, mark)| mark)..].iter().map(|span| span.text.as_ref()).collect())
    }

    #[test]
    fn a_quote_with_a_mark_is_an_alert() {
        assert_eq!(read("> [!NOTE]\n> The **pier** is closed."), (Some(Alert::Note), "The pier is closed.".into()));
        assert_eq!(read("> [!caution]  \n> Ice."), (Some(Alert::Caution), "Ice.".into()));
        assert_eq!(read("> [!TIP]\n>\n> Come early."), (Some(Alert::Tip), String::new()));
        for alert in Alert::ALL {
            assert_eq!(read(&format!("> [!{}]\n> x", alert.title())).0, Some(alert));
            assert!(crate::icons::known(alert.icon()), "{}", alert.icon());
        }
    }

    #[test]
    fn any_other_quote_stays_one() {
        for quote in ["> A note", "> [!NOTE] on one line", "> [!NEWS]\n> x", "> See [!NOTE]\n> x", "> `[!NOTE]` is how"] {
            assert_eq!(read(quote).0, None, "{quote}");
        }
    }
}
