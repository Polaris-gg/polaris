//! Quotes of a reply (`AssistantCitationChip.tsx`). "Cite" and "Reply" put them in the composer,
//! where they stand as chips, as they do over the sent message. What the user says about one is
//! written in a field at it (`AssistantCitationCommentEditor.tsx`), and a click on one goes to
//! the reply it was taken from (`useAssistantCitationTarget.ts`). Comments on lines are kept with
//! them and have chips of the same kind (`remarks.rs`).

use crate::app::{App, COMPOSER_ID, Msg, Page};
use crate::chat::clip_chars;
use crate::fit::fit;
use crate::icons::icon;
use crate::remarks::{self, RemarkMsg};
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::{El, key_of, solid, surface};
use iced::widget::{button, column, container, row, space, stack, text_editor};
use iced::{Alignment, Background, Border, Color, Length, Padding, Point, Rectangle, Shadow, Size, Task, Vector};
use polaris_core::context::{self, Quote};

/// The longest selection that can be cited, and the longest comment on one
/// (`ASSISTANT_CITATION_MAX_TEXT_LENGTH`, `ASSISTANT_CITATION_MAX_COMMENT_LENGTH`).
const CITE_MAX: usize = 8000;
const COMMENT_MAX: usize = 8000;
/// The field for a comment: its width (`w-80`), and about how tall it is with two lines.
const FIELD_W: f32 = 320.0;
const FIELD_H: f32 = 116.0;
const FIELD_ID: &str = "quote-comment";
/// Between the field and what it stands at.
const GAP: f32 = 4.0;

/// The field in which the user says something about a quote in the composer.
pub struct Comment {
    /// The quote's place among the composer's.
    quote: usize,
    words: text_editor::Content,
    /// "Cite" opened it: given up, the quote goes too (`removeOnCancel`).
    fresh: bool,
    /// What it stands at: the end of the selection, or the pencil on the quote's chip.
    at: Option<Rectangle>,
}

impl Comment {
    /// Whether it is about the composer's quote at `i`.
    pub(crate) fn is_on(&self, i: usize) -> bool {
        self.quote == i
    }
}

#[derive(Debug, Clone)]
pub enum QuoteMsg {
    /// To the reply that was quoted: the thread, the place of the message with the quote in it
    /// (past its end for the composer), and the quoted words.
    Open(String, usize, String),
    /// The pencil on a quote in the composer.
    Comment(usize),
    /// Where that pencil is.
    At(Rectangle),
    Edit(text_editor::Action),
    /// Enter, or "Save". `true`, with Ctrl or ⌘: the message goes with it.
    Save(bool),
    /// Escape, or "Cancel": what was written there is given up.
    Cancel,
    /// A click elsewhere: what was written there stays.
    Leave,
}

/// Where a quote's chip stands.
pub(crate) enum Place<'a> {
    /// Over a sent message: the thread, and the message's place in it.
    Sent(&'a str, usize),
    /// In the composer: the thread, which quote it is, and whether its comment is being written.
    Composer(&'a str, usize, bool),
}

/// The words on a quote's chip: its comment, or how the quote begins without the marks of its
/// Markdown, on one line.
fn label(quote: &Quote) -> String {
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = if quote.comment.is_empty() {
        let plain: Vec<&str> = quote.text.lines().map(|l| l.trim_start().trim_start_matches(['#', '>']).trim_start()).collect();
        flat(&plain.join(" ").replace(['`', '*'], ""))
    } else {
        flat(&quote.comment)
    };
    match words.char_indices().nth(64) {
        Some((end, _)) => format!("{}…", &words[..end]),
        None => words,
    }
}

/// Puts words of a reply among the composer's quotes, once: which of them they are, and whether
/// they are new there. `None`: they are too long, or nothing but blanks.
fn add(quotes: &mut Vec<Quote>, words: &str) -> Option<(usize, bool)> {
    let words = words.trim();
    if words.is_empty() || words.chars().count() > CITE_MAX {
        return None;
    }
    if let Some(at) = quotes.iter().position(|q| q.lines.is_none() && q.text == words) {
        return Some((at, false));
    }
    quotes.push(Quote { text: words.to_owned(), ..Quote::default() });
    Some((quotes.len() - 1, true))
}

fn too_long(comment: &str) -> bool {
    comment.trim().chars().count() > COMMENT_MAX
}

/// A chip in the color of its kind (`contextChipVariants`).
#[derive(Clone, Copy)]
pub(crate) struct Chip {
    accent: Color,
    line: Color,
    pub(crate) ink: Color,
}

impl Chip {
    /// In the color of this strength and hue; all kinds are as light as each other.
    pub(crate) fn of(t: Tokens, chroma: f32, hue: f32) -> Self {
        let accent = crate::theme::oklch(0.62, chroma, hue);
        let line = crate::theme::edge(fade(accent, 0.11), Color { a: 0.34 + 0.66 * t.border.a, ..crate::theme::mix_pub(t.border, accent, 0.34) });
        Self { accent, line, ink: crate::theme::mix_pub(t.foreground, accent, 0.22) }
    }

    /// Something in it to press. `lit`: how it looks while nothing points at it, and while something does.
    fn part<'a>(self, face: impl Into<El<'a>>, on: Msg, lit: [bool; 2]) -> El<'a> {
        let look = move |on: bool| button::Style { background: on.then_some(Background::Color(fade(self.accent, 0.17))), border: Border { radius: 4.0.into(), ..Default::default() }, text_color: self.ink, snap: false, ..Default::default() };
        button(face).padding(0).on_press(on).style(move |_, status| look(lit[usize::from(matches!(status, button::Status::Hovered | button::Status::Pressed))])).into()
    }

    /// A small button in it (`ContextChipAction`).
    pub(crate) fn act<'a>(self, t: Tokens, name: &str, glyph: f32, on: Msg, held: bool) -> El<'a> {
        self.part(container(icon(name, t.s(glyph), self.ink)).center(t.s(14.0)), on, [held, true])
    }

    pub(crate) fn around<'a>(self, content: impl Into<El<'a>>) -> El<'a> {
        container(content).padding([1, 6]).style(move |_| surface(fade(self.accent, 0.11), self.line, 6.0)).into()
    }
}

/// A quote as a chip (`ContextChip` of kind "citation"), which leads to its reply. In the
/// composer it has a pencil for the comment on it, and a button that drops it. A comment on lines
/// (kind "review-comment") says which, and leads to them; an excerpt of a terminal (kind
/// "terminal") and parts of a page (kind "element") only say where they are from.
pub(crate) fn chip<'a>(t: Tokens, quote: &Quote, place: Place) -> El<'a> {
    let lines = quote.lines.as_ref();
    let (glyph, look) = match lines {
        None => ("quote", Chip::of(t, 0.16, 259.0)),
        Some(lines) if lines.in_terminal() => ("terminal", Chip::of(t, 0.134, 163.0)),
        Some(lines) if lines.on_page() => ("mouse-pointer-click", Chip::of(t, 0.134, 70.0)),
        Some(_) => ("message-circle", Chip::of(t, 0.16, 292.0)),
    };
    let label = lines.map_or_else(|| label(quote), |lines| lines.label());
    let words = container(fit(label, t.s(12.0)).font(uifont::medium()).color(look.ink).line(t.s(15.0))).max_width(t.s(192.0));
    let face = row![icon(glyph, t.s(14.0), look.ink), words].spacing(4).align_y(Alignment::Center);
    let (thread, at, sent) = match place {
        Place::Sent(thread, at) => (thread, at, true),
        Place::Composer(thread, ..) => (thread, usize::MAX, false),
    };
    let open = match (lines, &place) {
        (None, _) => Msg::Quote(QuoteMsg::Open(thread.to_owned(), at, quote.text.clone())),
        (Some(lines), _) if lines.in_terminal() || lines.on_page() => Msg::Nothing,
        (Some(_), Place::Composer(_, i, _)) => Msg::Remark(RemarkMsg::Show(*i)),
        (Some(lines), Place::Sent(..)) => Msg::Remark(RemarkMsg::Open(lines.path.clone(), remarks::line_of(quote))),
    };
    let face = if matches!(open, Msg::Nothing) { face.into() } else { look.part(face, open, [false, sent]) };
    let mut all = row![face].spacing(4).align_y(Alignment::Center);
    if let Some(lines) = lines {
        if let Place::Composer(_, i, _) = place {
            all = all.push(look.act(t, "x", 11.0, Msg::DropQuote(i), false));
        }
        return ui::tip_of(t, look.around(all), remarks::details(t, quote, lines), remarks::DETAILS_W, Position::Top);
    }
    if let Place::Composer(_, i, writing) = place {
        let pencil = look.act(t, "pencil", 10.0, Msg::Quote(QuoteMsg::Comment(i)), writing);
        let pencil = if writing { crate::anim::probe(pencil, |r| Msg::Quote(QuoteMsg::At(r))) } else { ui::tip(t, pencil, if quote.comment.is_empty() { "Add a comment" } else { "Edit the comment" }, None, Position::Top) };
        all = all.push(row![pencil, look.act(t, "x", 11.0, Msg::DropQuote(i), false)].spacing(2).align_y(Alignment::Center));
    }
    let chip = look.around(all);
    match sent {
        true => ui::tip(t, chip, "View source", None, Position::Top),
        // The words themselves are in sight nowhere else once a comment stands for them.
        false if quote.comment.is_empty() => chip,
        false => ui::tip(t, chip, clip_chars(&quote.text, 300), None, Position::Bottom),
    }
}

impl App {
    pub(crate) fn quote_update(&mut self, msg: QuoteMsg) -> Task<Msg> {
        match msg {
            QuoteMsg::Open(thread, before, words) => return self.open_source(&thread, before, &words),
            QuoteMsg::Comment(i) => {
                let Some(q) = self.quotes.get(i) else { return Task::none() };
                let (words, said) = (q.text.clone(), q.comment.clone());
                let mut field = text_editor::Content::with_text(&said);
                field.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                self.comment = Some(Comment { quote: i, words: field, fresh: false, at: None });
                // Its words are marked where they stand in the chat, as long as the field is open.
                if let Some(thread) = self.active_thread.as_deref().and_then(|id| self.thread(id))
                    && let Some(at) = context::source_of(&thread.messages, usize::MAX, &words)
                {
                    crate::select::hold(key_of(&thread.id), at as u64, &words);
                }
            }
            QuoteMsg::At(r) => {
                if let Some(c) = self.comment.as_mut().filter(|c| !c.fresh) {
                    // Known where it goes, it is there: now it can take the keys.
                    if c.at.replace(r).is_none() {
                        return iced::widget::operation::focus(FIELD_ID);
                    }
                }
            }
            QuoteMsg::Edit(action) => {
                if let Some(c) = &mut self.comment {
                    c.words.perform(action);
                }
            }
            QuoteMsg::Save(send) => return self.comment_done(true, send),
            QuoteMsg::Leave => return self.comment_done(true, false),
            QuoteMsg::Cancel => return self.comment_done(false, false),
        }
        Task::none()
    }

    /// "Reply": the start of a reply is quoted, and what is typed next answers it.
    pub(crate) fn quote_reply(&mut self, reply: &str) {
        add(&mut self.quotes, &context::excerpt(reply));
    }

    /// "Cite": the selected words are quoted, and a field opens at them for what the user has to
    /// say about them.
    pub(crate) fn cite_selection(&mut self) -> Task<Msg> {
        let Some(cite) = self.cite.take() else { return Task::none() };
        let Some((quote, fresh)) = add(&mut self.quotes, &cite.text) else { return Task::none() };
        crate::select::clear();
        if let Some(id) = &self.active_thread {
            crate::select::hold(key_of(id), cite.source, cite.text.trim());
        }
        let words = text_editor::Content::with_text(&self.quotes[quote].comment);
        // The line the pointer let go on.
        let line = Rectangle::new(Point::new(cite.at.x, cite.at.y - 10.0), Size::new(0.0, 20.0));
        self.comment = Some(Comment { quote, words, fresh, at: Some(line) });
        iced::widget::operation::focus(FIELD_ID)
    }

    /// Closes the field: with what was written in it, or without. One that is too long stays open.
    fn comment_done(&mut self, keep: bool, send: bool) -> Task<Msg> {
        let Some(c) = &self.comment else { return Task::none() };
        let (i, words, fresh) = (c.quote, c.words.text(), c.fresh);
        if keep && too_long(&words) {
            return Task::none();
        }
        self.comment = None;
        crate::select::unmark();
        if let Some(quote) = self.quotes.get_mut(i) {
            if keep {
                quote.say(&words);
            } else if fresh {
                self.quotes.remove(i);
            }
        }
        if send {
            return self.update_inner(Msg::Send);
        }
        iced::widget::operation::focus(COMPOSER_ID)
    }

    /// Goes to the reply a quote was taken from, and marks its words there.
    fn open_source(&mut self, id: &str, before: usize, words: &str) -> Task<Msg> {
        let Some(at) = self.thread(id).and_then(|t| context::source_of(&t.messages, before, words)) else {
            self.say(crate::notes::Tone::Error, "Could not open the cited response", "It may have been removed. The selected text is still saved in your citation.");
            return Task::none();
        };
        self.show_message(id, at);
        crate::select::go_to(key_of(&id), at as u64, words, self.settings().calm);
        Task::none()
    }

    /// The button at the end of a reply's selected text (`AssistantSelectionToolbar.tsx`): a
    /// glass pill where the pointer let go, which quotes the selection in the composer.
    pub(crate) fn cite_layer<'a>(&'a self, t: Tokens) -> Option<El<'a>> {
        let cite = self.cite.as_ref().filter(|c| c.shown && self.page == Page::Chat)?;
        let too_long = cite.text.trim().chars().count() > CITE_MAX;
        let label = if too_long { "Shorten selection" } else { "Cite" };
        let ink = if too_long { t.muted_foreground } else { t.foreground };
        let face = row![icon("quote", t.s(14.0), t.muted_foreground), text(label).size(t.s(12.0)).font(uifont::medium()).color(ink).wrapping(Wrapping::None)].spacing(4).align_y(Alignment::Center);
        let glass = Color { a: 0.92 * t.popover.a, ..t.background };
        let pill = button(container(face).center_y(t.s(24.0)).padding([0, 7])).padding(0).on_press_maybe((!too_long).then_some(Msg::Cite)).style(move |_, status| {
            let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(glass)),
                border: Border { color: crate::theme::edge(glass, if hot { t.border } else { fade(t.border, 0.6) }), width: 1.0, radius: 99.0.into() },
                shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.18), offset: Vector::new(0.0, 1.0), blur_radius: 3.0 },
                text_color: ink,
                ..Default::default()
            }
        });
        let size = Size::new(t.s(if too_long { 142.0 } else { 58.0 }), t.s(24.0));
        let (left, top) = ui::place_in(self.window, cite.at, size);
        Some(container(pill).padding(Padding { top, left, ..Padding::ZERO }).into())
    }

    /// The field for a comment on a quote: under the selection it was opened from, or over the
    /// pencil on the quote's chip, its right edge in line with that.
    pub(crate) fn comment_layer<'a>(&'a self, t: Tokens) -> Option<El<'a>> {
        let c = self.comment.as_ref().filter(|_| self.page == Page::Chat)?;
        let at = c.at?;
        let on = |m: QuoteMsg| Msg::Quote(m);
        let act = |a| Msg::Quote(QuoteMsg::Edit(a));
        let long = too_long(&c.words.text());
        let field = text_editor(&c.words)
            .id(FIELD_ID)
            .font(uifont::current())
            .placeholder("Add an optional comment...")
            .on_action(act)
            .height(Length::Shrink)
            .min_height(t.s(64.0))
            .max_height(t.s(160.0))
            .size(t.s(14.0))
            .line_height(20.0 / 14.0)
            .padding([6, 4])
            .key_binding(|kp| {
                use iced::keyboard::{Key, key::Named};
                // Enter saves, with Ctrl or ⌘ it sends too, and with Shift it is a new line.
                if matches!(kp.key, Key::Named(Named::Enter)) && !kp.modifiers.shift() && matches!(kp.status, text_editor::Status::Focused { .. }) {
                    return Some(text_editor::Binding::Custom(Msg::Quote(QuoteMsg::Save(kp.modifiers.command()))));
                }
                text_editor::Binding::from_key_press(kp)
            })
            .style(move |_, _| text_editor::Style { background: Background::Color(Color::TRANSPARENT), border: Border::default(), placeholder: t.muted_foreground, value: t.foreground, selection: t.primary_subtle });
        let field = crate::fields::editor(field, "quote-comment", &c.words, act);
        let save = ui::btn(if long { "Shorten comment" } else { "Save" }).small().primary().on_maybe((!long).then_some(on(QuoteMsg::Save(false)))).el(t);
        let buttons = row![space::horizontal(), ui::btn("Cancel").small().on(on(QuoteMsg::Cancel)).el(t), save].spacing(8).align_y(Alignment::Center);
        let mut body = column![field];
        if long {
            body = body.push(container(text("Comments can contain up to 8,000 characters.").size(t.s(12.0)).color(t.error_text)).padding(Padding { top: 4.0, ..Padding::ZERO }));
        }
        body = body.push(container(buttons).padding(Padding { top: 8.0, ..Padding::ZERO }));
        let w = t.s(FIELD_W);
        let card = container(body).width(w).padding([8, 12]).style(ui::popover(t, ui::MENU_RADIUS));
        let below = c.fresh && at.y + at.height + GAP + t.s(FIELD_H) < self.window.height - 8.0;
        let card: El<'a> = crate::anim::reveal(solid(crate::winter::frost(card, ui::MENU_RADIUS)), t.popover, ui::MENU_RADIUS).popover((1.0, if below { 0.0 } else { 1.0 })).into();
        let left = (at.x + at.width - w).clamp(8.0, (self.window.width - w - 8.0).max(8.0));
        let place = container(card).width(Length::Fill).height(Length::Fill);
        let place = match below {
            true => place.padding(Padding { top: at.y + at.height + GAP, left, ..Padding::ZERO }),
            false => place.align_bottom(Length::Fill).padding(Padding { left, bottom: (self.window.height - at.y + GAP).max(0.0), ..Padding::ZERO }),
        };
        Some(stack![ui::around(on(QuoteMsg::Leave)), place].into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_reads_on_one_line() {
        assert_eq!(label(&"Use  a\n\nmutex".into()), "Use a mutex");
        assert_eq!(label(&"## Done\n\nI added `clamp` next to **sum**.".into()), "Done I added clamp next to sum.");
        let long = label(&"word ".repeat(40).as_str().into());
        assert_eq!(long.chars().count(), 65, "64 characters and an ellipsis");
        // A comment stands for the words it is about, as it was written.
        let said = Quote { text: "Use a mutex".into(), comment: "Why *not*\na channel?".into(), lines: None };
        assert_eq!(label(&said), "Why *not* a channel?");
    }

    #[test]
    fn words_are_quoted_once() {
        let mut quotes = vec![];
        assert_eq!(add(&mut quotes, "  the clamp helper\n\nand its test  "), Some((0, true)));
        assert_eq!(add(&mut quotes, "Or a channel."), Some((1, true)));
        quotes[0].say("Why?");
        assert_eq!(add(&mut quotes, "the clamp helper\n\nand its test"), Some((0, false)), "there already, with what was said about it");
        assert_eq!((quotes.len(), quotes[0].comment.as_str()), (2, "Why?"));
        assert_eq!(add(&mut quotes, "  \n "), None);
        assert_eq!(add(&mut quotes, &"x".repeat(CITE_MAX + 1)), None);
        assert_eq!(add(&mut quotes, &"x".repeat(CITE_MAX)), Some((2, true)));
        assert!(too_long(&"x".repeat(COMMENT_MAX + 1)) && !too_long(&format!(" {}\n", "x".repeat(COMMENT_MAX))));
    }
}
