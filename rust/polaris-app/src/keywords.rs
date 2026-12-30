//! Keywords over the composer (`polaris_core::keywords`): the strip of chips, a chip's menu and
//! the list in Settings. A click on a keyword puts it where the caret is.
//!
//! This app's own feature: the Electron app has none, so the strip is drawn with its pieces
//! (the small chips of the composer, its menus, its settings rows).

use crate::app::*;
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::{Row, button, container, mouse_area, row, space, text_editor};
use iced::{Alignment, Color, Length, Point, Shadow, Task};
use polaris_core::keywords as rules;
use polaris_core::model::Message;

/// The strip's field, where a new keyword is typed.
pub const FIELD_ID: &str = "keyword-new";
/// How many of the newest prompts are read for the words typed often.
const PROMPTS_READ: usize = 600;
/// How many turned-down words are remembered.
const DISMISSED_KEPT: usize = 200;
/// The letters of a keyword a chip shows; the rest is in its tooltip.
const CHIP_CHARS: usize = 32;

/// A chip of the strip: a keyword of the list by its place, or a word that is offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chip {
    Own(usize),
    Offered(String),
}

/// The menu of a chip (right-click).
#[derive(Clone, Debug)]
pub struct ChipMenu {
    pub chip: Chip,
    pub at: Point,
}

#[derive(Clone, Debug)]
pub enum KeywordMsg {
    /// A click on a chip: its words go in at the caret.
    Insert(Chip),
    /// An offered word joins the list.
    Keep(String),
    /// An offered word is turned down for good.
    Dismiss(String),
    Remove(usize),
    /// The strip's field: opened and typed into with `Some`, closed with `None`.
    Adding(Option<String>),
    AddSubmit,
    Menu(Chip),
    CloseMenu,
    /// Settings: what is typed into "Add a keyword", and its button.
    New(String),
    NewSubmit,
    /// Settings: the keys pressed next become this keyword's shortcut; `None` ends listening.
    Listen(Option<usize>),
    /// The keys pressed while Settings listens.
    Pressed(rules::Combo),
    ClearShortcut(usize),
}

/// What the app keeps of the keywords while it runs. The list itself is in the settings.
#[derive(Default)]
pub struct Keywords {
    /// The words offered now, read from the prompts when one is sent.
    pub offered: Vec<String>,
    /// The strip's field, while a keyword is typed into it.
    pub adding: Option<String>,
    /// The field in Settings.
    pub new: String,
    /// Why the last keyword was not taken.
    pub trouble: Option<&'static str>,
    pub menu: Option<ChipMenu>,
    /// The keyword whose shortcut Settings is listening for.
    pub listening: Option<usize>,
    /// Why the keys pressed could not be the shortcut of the keyword at that place.
    pub clash: Option<(usize, String)>,
}

fn clipped(typed: String) -> String {
    typed.chars().take(rules::MAX_LEN).collect()
}

impl App {
    pub fn keyword_update(&mut self, msg: KeywordMsg) -> Task<Msg> {
        match msg {
            KeywordMsg::Insert(chip) => {
                self.keywords.menu = None;
                let words = match chip {
                    Chip::Own(i) => self.settings().keywords.get(i).map(|k| k.text.clone()),
                    Chip::Offered(word) => Some(word),
                };
                if let Some(words) = words {
                    return self.insert_keyword(&words);
                }
            }
            KeywordMsg::Keep(word) => {
                self.keywords.menu = None;
                self.keywords.trouble = rules::add(&mut self.store.state.settings.keywords, &word).err().map(rules::Refused::words);
                self.keywords_changed();
            }
            KeywordMsg::Dismiss(word) => {
                self.keywords.menu = None;
                let turned_down = &mut self.store.state.settings.keywords_dismissed;
                if !turned_down.iter().any(|w| w.to_lowercase() == word.to_lowercase()) {
                    turned_down.push(word);
                }
                // The oldest go first: a word turned down long ago may be offered again.
                let over = turned_down.len().saturating_sub(DISMISSED_KEPT);
                turned_down.drain(..over);
                self.keywords_changed();
            }
            KeywordMsg::Remove(i) => {
                self.keywords.menu = None;
                let list = &mut self.store.state.settings.keywords;
                if i < list.len() {
                    list.remove(i);
                }
                self.keywords_changed();
            }
            KeywordMsg::Adding(typed) => {
                self.keywords.trouble = None;
                let opening = typed.is_some() && self.keywords.adding.is_none();
                let closing = typed.is_none();
                self.keywords.adding = typed.map(clipped);
                if opening {
                    return iced::widget::operation::focus(FIELD_ID);
                }
                if closing {
                    return iced::widget::operation::focus(COMPOSER_ID);
                }
            }
            KeywordMsg::AddSubmit => {
                let Some(typed) = self.keywords.adding.take() else { return Task::none() };
                match rules::add(&mut self.store.state.settings.keywords, &typed) {
                    Ok(_) => self.keywords_changed(),
                    // Enter in an empty field closes it.
                    Err(rules::Refused::Empty) => {}
                    Err(refused) => {
                        self.keywords.trouble = Some(refused.words());
                        self.keywords.adding = Some(typed);
                        return Task::none();
                    }
                }
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            KeywordMsg::Menu(chip) => self.keywords.menu = Some(ChipMenu { chip, at: self.cursor }),
            KeywordMsg::CloseMenu => self.keywords.menu = None,
            KeywordMsg::New(typed) => {
                self.keywords.trouble = None;
                self.keywords.new = clipped(typed);
            }
            KeywordMsg::NewSubmit => match rules::add(&mut self.store.state.settings.keywords, &self.keywords.new) {
                Ok(_) => {
                    self.keywords.new.clear();
                    self.keywords.trouble = None;
                    self.keywords_changed();
                }
                Err(refused) => self.keywords.trouble = Some(refused.words()),
            },
            KeywordMsg::Listen(at) => {
                self.keywords.clash = None;
                self.keywords.listening = at.filter(|i| *i < self.settings().keywords.len());
            }
            KeywordMsg::Pressed(combo) => {
                let Some(at) = self.keywords.listening else { return Task::none() };
                let runs = || self.store.state.projects.iter().find_map(|p| crate::scripts::holder(&p.scripts, &combo, None)).map(|s| format!("{} runs “{}”.", combo.label(crate::keys::COMMAND), s.name));
                match crate::keys::clash(&combo, &self.settings().keywords, at).or_else(runs) {
                    // It goes on listening: the next keys may be free.
                    Some(why) => self.keywords.clash = Some((at, why)),
                    None => {
                        if let Some(k) = self.store.state.settings.keywords.get_mut(at) {
                            k.shortcut = Some(combo);
                        }
                        (self.keywords.listening, self.keywords.clash) = (None, None);
                        self.persist();
                    }
                }
            }
            KeywordMsg::ClearShortcut(i) => {
                if let Some(k) = self.store.state.settings.keywords.get_mut(i) {
                    k.shortcut = None;
                }
                (self.keywords.listening, self.keywords.clash) = (None, None);
                self.persist();
            }
        }
        Task::none()
    }

    /// The list or what is turned down changed: it is saved, and the offer is made anew.
    fn keywords_changed(&mut self) {
        // The places in the list may have moved.
        (self.keywords.listening, self.keywords.clash) = (None, None);
        self.persist();
        self.refresh_keyword_offers();
    }

    /// Reads the user's newest prompts for the words typed often (`rules::suggest`). Done when
    /// a prompt is sent and when the list changes, not while drawing.
    pub fn refresh_keyword_offers(&mut self) {
        let state = &self.store.state;
        if !state.settings.keywords_on || !state.settings.keyword_offers {
            self.keywords.offered.clear();
            return;
        }
        let mut threads: Vec<&polaris_core::model::Thread> = state.threads.iter().collect();
        threads.sort_by_key(|t| std::cmp::Reverse(t.updated_at));
        let prompts = threads
            .iter()
            .flat_map(|t| t.messages.iter().rev())
            .filter_map(|m| match m {
                Message::User { text, .. } => Some(polaris_core::recall::recallable(text)),
                _ => None,
            })
            .filter(|prompt| !prompt.is_empty())
            .take(PROMPTS_READ);
        let names: Vec<&str> = state.projects.iter().map(|p| p.name.as_str()).collect();
        self.keywords.offered = rules::suggest(prompts, &names, &state.settings.keywords, &state.settings.keywords_dismissed);
    }

    /// Puts a keyword into the composer where the caret is, in place of what is selected, with
    /// the spaces it needs around it (`rules::insertion`), and hands the keyboard to the composer.
    pub(crate) fn insert_keyword(&mut self, words: &str) -> Task<Msg> {
        use text_editor::{Action, Edit};
        if self.page != Page::Chat || self.active_thread.is_none() {
            return Task::none();
        }
        let cursor = self.editor.cursor();
        let (from, to) = match cursor.selection {
            Some(other) if (other.line, other.column) < (cursor.position.line, cursor.position.column) => (other, cursor.position),
            Some(other) => (cursor.position, other),
            None => (cursor.position, cursor.position),
        };
        let before = self.editor.line(from.line).and_then(|l| l.text.get(..from.column.min(l.text.len())).and_then(|s| s.chars().last())).or((from.line > 0).then_some('\n'));
        let after = self.editor.line(to.line).and_then(|l| l.text.get(to.column.min(l.text.len())..).and_then(|s| s.chars().next())).or((to.line + 1 < self.editor.line_count()).then_some('\n'));
        self.editor.perform(Action::Edit(Edit::Paste(std::sync::Arc::new(rules::insertion(before, after, words)))));
        iced::widget::operation::focus(COMPOSER_ID)
    }

    /// The strip between the composer's text and its buttons: the user's keywords, the words
    /// offered, and "+", or the field for a new one if it is `here`. `None` while keywords are off.
    pub fn keyword_strip<'a>(&'a self, t: Tokens, here: bool) -> Option<El<'a>> {
        let st = self.settings();
        if !st.keywords_on {
            return None;
        }
        let send = |m: KeywordMsg| Msg::Keyword(m);
        let ink = fade(t.foreground, 0.82);
        let base = fade(t.muted, 0.7);
        let line = crate::theme::edge(base, t.border);
        let mut chips: Vec<El<'a>> = Vec::new();
        for (i, k) in st.keywords.iter().enumerate() {
            let face = button(container(fit(crate::chat::clip_chars(&k.text, CHIP_CHARS), t.s(12.0)).color(ink).line(t.s(16.0))).center_y(t.s(22.0)).padding([0, 8]))
                .padding(0)
                .on_press(send(KeywordMsg::Insert(Chip::Own(i))))
                .style(|_, _| button::Style::default());
            let chip = crate::anim::hover(face, t.accent, 6.0).base(base, Some(line), Shadow::default());
            let chip = mouse_area(chip).on_right_press(send(KeywordMsg::Menu(Chip::Own(i))));
            // The whole keyword, and the keys that put it in when it has some.
            let says = match &k.shortcut {
                Some(combo) => format!("{}  ({})", k.text, combo.label(crate::keys::COMMAND)),
                None => k.text.clone(),
            };
            chips.push(ui::tip(t, chip, says, None, Position::Top));
        }
        for word in &self.keywords.offered {
            // A word typed often: quieter than a keyword, with a spark before it and "+" to keep it.
            let name = button(
                container(row![icon("sparkles", t.s(11.0), t.primary_text), fit(crate::chat::clip_chars(word, CHIP_CHARS), t.s(12.0)).color(t.muted_foreground).line(t.s(16.0))].spacing(5).align_y(Alignment::Center))
                    .center_y(t.s(22.0))
                    .padding(iced::Padding { left: 8.0, right: 4.0, ..iced::Padding::ZERO }),
            )
            .padding(0)
            .on_press(send(KeywordMsg::Insert(Chip::Offered(word.clone()))))
            .style(|_, _| button::Style::default());
            let name = ui::tip(t, crate::anim::hover(name, t.accent, 6.0), format!("You type “{word}” often. Click to put it in."), None, Position::Top);
            let keep = button(container(icon("plus", t.s(11.0), t.muted_foreground)).center(t.s(18.0))).padding(0).on_press(send(KeywordMsg::Keep(word.clone()))).style(|_, _| button::Style::default());
            let keep = ui::tip(t, crate::anim::hover(keep, t.accent, 5.0), "Keep as a keyword", None, Position::Top);
            let chip = container(row![name, keep, space().width(2)].align_y(Alignment::Center)).style(move |_| surface(Color::TRANSPARENT, fade(line, 0.8), 6.0));
            chips.push(mouse_area(chip).on_right_press(send(KeywordMsg::Menu(Chip::Offered(word.clone())))).into());
        }
        let adding = self.keywords.adding.as_ref().filter(|_| here);
        match adding {
            Some(typed) => {
                let field = crate::fields::input("New keyword", typed, move |s| Msg::Keyword(KeywordMsg::Adding(Some(s))), |i| {
                    i.id(FIELD_ID).font(uifont::current()).on_submit(Msg::Keyword(KeywordMsg::AddSubmit)).size(t.s(12.0)).padding([2, 8]).width(t.s(190.0)).style(move |_, s| input_style(t, s))
                });
                let close = button(container(icon("x", t.s(11.0), t.muted_foreground)).center(t.s(22.0))).padding(0).on_press(send(KeywordMsg::Adding(None))).flat(None, t.accent, t.muted_foreground, 6.0);
                chips.push(row![field, close].spacing(2).align_y(Alignment::Center).into());
            }
            None => {
                // With nothing in the strip yet the button says what it is for.
                let empty = st.keywords.is_empty() && self.keywords.offered.is_empty();
                let mut face = row![icon("plus", t.s(12.0), t.muted_foreground)].spacing(5).align_y(Alignment::Center);
                if empty {
                    face = face.push(text("Add keyword").size(t.s(12.0)).color(t.muted_foreground).wrapping(Wrapping::None));
                }
                let add = button(container(face).center_y(t.s(22.0)).padding([0, if empty { 8 } else { 5 }])).padding(0).on_press(send(KeywordMsg::Adding(Some(String::new())))).flat(None, t.accent, t.muted_foreground, 6.0);
                chips.push(if empty { add } else { ui::tip(t, add, "Add a keyword", None, Position::Top) });
            }
        }
        if let Some(trouble) = self.keywords.trouble.filter(|_| adding.is_some()) {
            chips.push(text(trouble).size(t.s(12.0)).color(t.error_text).wrapping(Wrapping::None).into());
        }
        Some(Row::with_children(chips).spacing(6).align_y(Alignment::Center).wrap().vertical_spacing(6).into())
    }

    /// Right-click on a chip: a keyword can be taken off the list, an offered word kept or
    /// turned down.
    pub fn keyword_menu_overlay<'a>(&'a self, t: Tokens, menu: &'a ChipMenu) -> El<'a> {
        let it = |name: &'static str, label: &'static str, msg: KeywordMsg| ui::item(label).icon(name).on(Msg::Keyword(msg));
        let rows: Vec<El<'a>> = match &menu.chip {
            Chip::Own(i) => vec![it("corner-down-left", "Put it in", KeywordMsg::Insert(menu.chip.clone())).el(t), it("trash", "Remove keyword", KeywordMsg::Remove(*i)).danger().el(t)],
            Chip::Offered(word) => vec![
                it("corner-down-left", "Put it in", KeywordMsg::Insert(menu.chip.clone())).el(t),
                it("plus", "Keep as a keyword", KeywordMsg::Keep(word.clone())).el(t),
                it("x", "Don't offer this word", KeywordMsg::Dismiss(word.clone())).el(t),
            ],
        };
        let height = rows.len() as f32 * 28.0 + 8.0;
        ui::floating(t, self.window, ui::menu(t, 210.0, rows), menu.at, iced::Size::new(t.s(210.0), t.s(height)), Msg::Keyword(KeywordMsg::CloseMenu))
    }

    /// Settings → General → Keywords: the switches, the list and the field that adds to it.
    pub fn keywords_card(&self, t: Tokens) -> El<'_> {
        use crate::settings_view::{card, setting_row, sw};
        let st = self.settings();
        let mut rows: Vec<El<'_>> = vec![setting_row(
            t,
            "Keywords",
            "Keep words and sentences you type often in a strip over the composer's buttons. A click on one puts it where you are typing.",
            sw(t, st.keywords_on, |_| Msg::Toggle(Flag::Keywords)),
        )];
        if st.keywords_on {
            rows.push(setting_row(
                t,
                "Offer words I type often",
                "Long words from your own prompts, a project's name for one, are offered in the strip. They are read on this computer and go nowhere.",
                sw(t, st.keyword_offers, |_| Msg::Toggle(Flag::KeywordOffers)),
            ));
            for (i, k) in st.keywords.iter().enumerate() {
                let remove = ui::IconBtn::new("trash").on(Msg::Keyword(KeywordMsg::Remove(i))).el(t, "Remove keyword", None, Position::Top);
                let words = fit(k.text.as_str(), t.s(14.0)).color(t.foreground).width(Length::Fill);
                let listening = self.keywords.listening == Some(i);
                // The keyword's shortcut: its keys (a click listens for new ones), or the
                // button that starts listening; while listening, what to press.
                let keys: El<'_> = match (&k.shortcut, listening) {
                    (_, true) => {
                        let ask = container(text(format!("Press {} or Alt with a key…", crate::keys::COMMAND)).size(t.s(12.0)).color(t.primary_text).wrapping(Wrapping::None))
                            .center_y(t.s(24.0))
                            .padding([0, 8])
                            .style(move |_| surface(fade(t.primary, 0.1), fade(t.primary_text, 0.55), 6.0));
                        row![ask, ui::btn("Cancel").small().ghost().on(Msg::Keyword(KeywordMsg::Listen(None))).el(t)].spacing(6).align_y(Alignment::Center).into()
                    }
                    (Some(combo), false) => {
                        let caps = Row::with_children(combo.caps(crate::keys::COMMAND).iter().map(|cap| crate::settings_view::key_cap(t, cap))).spacing(6).align_y(Alignment::Center);
                        let change = button(container(caps).center_y(t.s(24.0)).padding([0, 4])).padding(0).on_press(Msg::Keyword(KeywordMsg::Listen(Some(i)))).flat(None, t.accent, t.foreground, 6.0);
                        let clear = ui::IconBtn::new("x").on(Msg::Keyword(KeywordMsg::ClearShortcut(i))).el(t, "Remove the shortcut", None, Position::Top);
                        row![ui::tip(t, change, "Change the shortcut", None, Position::Top), clear].spacing(2).align_y(Alignment::Center).into()
                    }
                    (None, false) => ui::btn("Set shortcut").small().ghost().icon("keyboard").on(Msg::Keyword(KeywordMsg::Listen(Some(i)))).el(t),
                };
                let mut line = iced::widget::column![row![words, keys, remove].spacing(12).align_y(Alignment::Center)].spacing(4);
                if let Some((_, why)) = self.keywords.clash.as_ref().filter(|(at, _)| *at == i) {
                    line = line.push(text(why.as_str()).size(t.s(12.0)).color(t.error_text));
                }
                rows.push(container(line).padding([6, 16]).width(Length::Fill).into());
            }
            let field = crate::fields::input("A word or a sentence", &self.keywords.new, |s| Msg::Keyword(KeywordMsg::New(s)), |i| {
                i.font(uifont::current()).on_submit(Msg::Keyword(KeywordMsg::NewSubmit)).size(t.s(14.0)).padding(6).style(move |_, s| input_style(t, s))
            });
            let add = ui::btn("Add").small().on_maybe((!self.keywords.new.trim().is_empty()).then_some(Msg::Keyword(KeywordMsg::NewSubmit))).el(t);
            let mut adder = iced::widget::column![row![field, add].spacing(8).align_y(Alignment::Center)].spacing(6);
            if let Some(trouble) = self.keywords.trouble.filter(|_| self.keywords.adding.is_none()) {
                adder = adder.push(text(trouble).size(t.s(12.0)).color(t.error_text));
            }
            rows.push(container(adder).padding([10, 16]).width(Length::Fill).into());
        }
        card(t, Some("Keywords"), rows)
    }
}
