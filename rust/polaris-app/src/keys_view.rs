//! Settings → Keybindings (`KeybindingsSettings.tsx` in the Electron app): every shortcut with its
//! keys, which a click changes. What they do and which there are is in `keys.rs`.

use crate::app::*;
use crate::keys::{self, Asks, COMMAND, Clash, SHORTCUTS};
use crate::settings_view::{key_cap, setting_row};
use crate::theme::Tokens;
use crate::ui::{self, IconBtn, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::{Column, Row, button, column, container, mouse_area, row, space};
use iced::{Alignment, Length, Task};
use polaris_core::keywords::Combo;

/// The list's search field.
const SEARCH: &str = "keys-search";

#[derive(Clone, Debug)]
pub enum KeysMsg {
    /// The keys pressed next become those of this row of the table; `None` ends listening.
    Listen(Option<usize>),
    /// The keys pressed while the page listens.
    Pressed(Combo),
    /// The row that has these keys gives them up for the one that asks.
    Take,
    /// The row has no keys from here on.
    Clear(usize),
    /// It gets those back that it came with.
    Reset(usize),
    /// All of them do. The first press only asks.
    ResetAll,
    /// The pointer came over a row, or left it.
    Over(usize, bool),
    /// The search field: opened and typed into with `Some`, closed with `None`.
    Search(Option<String>),
    /// The focus left it.
    SearchLeft,
}

/// What the page keeps while it is in sight. The keys themselves are in the settings.
#[derive(Default)]
pub struct KeysPage {
    pub(crate) listening: Option<usize>,
    /// The keys that the row that listens could not have, and why.
    clash: Option<(Combo, Clash)>,
    over: Option<usize>,
    /// "Reset" was pressed once.
    sure: bool,
    search: Option<String>,
}

impl App {
    /// The shortcuts are as the user has them.
    pub(crate) fn bind_keys(&self) {
        let st = self.settings();
        let words = st.keywords.iter().filter(|_| st.keywords_on).filter_map(|k| k.shortcut.clone());
        let actions = self.store.state.projects.iter().flat_map(|p| &p.scripts).filter_map(|s| s.shortcut.clone());
        keys::bind(&st.shortcuts, &words.chain(actions).collect::<Vec<_>>());
    }

    /// Why these keys cannot be had: they are none, or a shortcut of the app, a keyword or an
    /// action of a project has them.
    pub(crate) fn keys_clash(&self, keys: &Combo, asks: Asks) -> Option<Clash> {
        let runs = || self.store.state.projects.iter().find_map(|p| crate::scripts::holder(&p.scripts, keys, None)).map(|s| Clash { why: format!("{} runs “{}”.", keys.label(COMMAND), s.name), row: None });
        keys::clash(keys, asks, &self.settings().keywords).or_else(runs)
    }

    pub(crate) fn keys_update(&mut self, msg: KeysMsg) -> Task<Msg> {
        let page = &mut self.keys;
        page.sure &= matches!(msg, KeysMsg::Over(..) | KeysMsg::ResetAll);
        match msg {
            KeysMsg::Listen(row) => (page.listening, page.clash) = (row, None),
            KeysMsg::Pressed(keys) => {
                if let Some(row) = page.listening {
                    self.ask_keys(row, keys);
                }
            }
            KeysMsg::Take => {
                if let (Some(row), Some((keys, Clash { row: Some(other), .. }))) = (page.listening, page.clash.take()) {
                    self.set_keys(other, None);
                    self.ask_keys(row, keys);
                }
            }
            KeysMsg::Clear(row) => self.set_keys(row, None),
            KeysMsg::Reset(row) => self.ask_keys(row, SHORTCUTS[row].keys()),
            KeysMsg::ResetAll if !page.sure => page.sure = true,
            KeysMsg::ResetAll => {
                (page.listening, page.clash, page.sure) = (None, None, false);
                self.store.state.settings.shortcuts.clear();
                self.persist();
            }
            KeysMsg::Over(row, true) => page.over = Some(row),
            KeysMsg::Over(row, false) => page.over = page.over.filter(|over| *over != row),
            KeysMsg::Search(typed) => {
                let opens = typed.is_some() && page.search.is_none();
                page.search = typed;
                if opens {
                    return iced::widget::operation::focus(SEARCH);
                }
            }
            KeysMsg::SearchLeft => page.search = page.search.take().filter(|typed| !typed.trim().is_empty()),
        }
        Task::none()
    }

    /// The row gets these keys if they are free. Else the page says who has them and goes on
    /// listening: the next ones may be.
    fn ask_keys(&mut self, row: usize, keys: Combo) {
        match self.keys_clash(&keys, Asks::Row(row)) {
            Some(clash) => (self.keys.listening, self.keys.clash) = (Some(row), Some((keys, clash))),
            None => self.set_keys(row, Some(keys)),
        }
    }

    fn set_keys(&mut self, row: usize, keys: Option<Combo>) {
        let s = &SHORTCUTS[row];
        let changes = &mut self.store.state.settings.shortcuts;
        // Those it comes with are no change.
        if keys.as_ref() == Some(&s.keys()) {
            changes.remove(s.id);
        } else {
            changes.insert(s.id.to_owned(), keys);
        }
        (self.keys.listening, self.keys.clash) = (None, None);
        self.persist();
    }

    /// The page: the shortcuts, and the keys of terminals, pages, fields, keywords and actions.
    pub(crate) fn keys_page(&self, t: Tokens) -> Column<'_, Msg> {
        let typed = self.keys.search.as_deref().unwrap_or_default().to_lowercase();
        let wanted = |what: &str, caps: &[String]| {
            let hay = format!("{what} {}", caps.join("+")).to_lowercase();
            typed.split_whitespace().all(|word| hay.contains(word))
        };
        let own = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
        let of = |keys: &Combo| keys.caps(COMMAND);
        // While a terminal or a page has the keys, only a few of the app's shortcuts hold.
        let everywhere = || SHORTCUTS.iter().enumerate().filter(|(_, s)| keys::EVERYWHERE.contains(&s.action)).filter_map(|(at, s)| Some((s.what.to_owned(), of(&keys::keys_of(at)?))));
        let terminal = crate::term_keys::OWN.iter().map(|(own, .., what)| ((*what).to_owned(), crate::term_keys::caps(*own))).chain(everywhere());
        let page = crate::page_keys::OWN.iter().map(|(own, .., what)| ((*what).to_owned(), crate::page_keys::caps(*own))).chain(everywhere());
        let typing = [
            ("Send the message", own(&["Enter"])),
            ("Send it the other way: at once, or into the queue", own(&[COMMAND, "Enter"])),
            ("Start a new line", own(&["Shift", "Enter"])),
            ("Edit the last queued message", own(&["Alt", "Up"])),
            ("Plan first, or build", own(&["Shift", "Tab"])),
            ("Take back what was just done to a thread", own(&[COMMAND, "Z"])),
            ("Open a project's or a thread's menu", own(&["Right click"])),
        ];
        let st = self.settings();
        let words = st.keywords.iter().filter(|_| st.keywords_on).filter_map(|k| Some((format!("Put in “{}”", crate::chat::clip_chars(&k.text, 48)), of(k.shortcut.as_ref()?))));
        let actions = self.store.state.projects.iter().flat_map(|p| p.scripts.iter().filter_map(|s| Some((format!("{} in {}", s.name, p.name), of(s.shortcut.as_ref()?)))));
        let groups: [(&str, Vec<(String, Vec<String>)>); 5] = [
            ("In a terminal", terminal.collect()),
            ("In a web page", page.collect()),
            ("Typing", typing.into_iter().map(|(what, keys)| (what.to_owned(), keys)).collect()),
            ("Keywords", words.collect()),
            ("Project actions", actions.collect()),
        ];

        let shown = SHORTCUTS.iter().enumerate().filter(|(_, s)| !s.bare).filter(|(at, s)| wanted(s.what, &keys::keys_of(*at).as_ref().map(of).unwrap_or_default()));
        let rows: Vec<El<'_>> = shown.map(|(at, _)| self.keys_row(t, at)).collect();
        let row = |(what, keys): (String, Vec<String>)| wanted(&what, &keys).then(|| setting_row(t, &what, "", caps(t, &keys)));
        let groups = groups.into_iter().map(|(title, rows)| (title, rows.into_iter().filter_map(row).collect::<Vec<_>>())).filter(|(_, rows)| !rows.is_empty());
        let groups: Vec<El<'_>> = groups.map(|(title, rows)| ui::group(t, title, None, ui::rows(t, rows))).collect();
        let head = self.keys_head(t, rows.len());
        let body: El<'_> = if !rows.is_empty() {
            ui::rows(t, rows)
        } else {
            let (says, room) = if groups.is_empty() { ("No keybindings match your search.", 48) } else { ("Only among the keys below.", 12) };
            container(text(says).size(t.s(14.0)).color(t.muted_foreground)).center_x(Length::Fill).padding([room, 16]).into()
        };
        column![ui::group(t, "Keybindings", Some(head), body)].extend(groups)
    }

    /// How many there are, a search among them, and the way back for all.
    fn keys_head(&self, t: Tokens, many: usize) -> El<'_> {
        let changed = self.settings().shortcuts.len();
        let search: El<'_> = match &self.keys.search {
            None => {
                let count = text(format!("{many} bindings")).size(t.s(11.0)).color(t.muted_foreground);
                row![count, IconBtn::new("search").small().on(Msg::Keys(KeysMsg::Search(Some(String::new())))).el(t, "Search keybindings", None, Position::Top)].spacing(6).align_y(Alignment::Center).into()
            }
            Some(typed) => {
                let field = crate::fields::input("Search keybindings", typed, |s| Msg::Keys(KeysMsg::Search(Some(s))), |i| {
                    i.id(SEARCH).font(uifont::current()).size(t.s(12.0)).padding([4, 8]).width(t.s(176.0)).style(move |_, s| input_style(t, s))
                });
                crate::fields::naming(field, Msg::Keys(KeysMsg::SearchLeft), Msg::Keys(KeysMsg::Search(None)))
            }
        };
        let label = match (self.keys.sure, changed) {
            (false, _) => "Reset all".to_owned(),
            (true, 1) => "Reset 1 change?".to_owned(),
            (true, n) => format!("Reset {n} changes?"),
        };
        let reset = ui::btn(label).small().on(Msg::Keys(KeysMsg::ResetAll));
        let reset = (changed > 0).then(|| if self.keys.sure { reset.danger().el(t) } else { reset.ghost().el(t) });
        Row::new().push(reset).push(search).spacing(6).align_y(Alignment::Center).into()
    }

    /// One of the shortcuts: what it does, and its keys as a button that listens for others.
    fn keys_row(&self, t: Tokens, at: usize) -> El<'_> {
        let s = &SHORTCUTS[at];
        let (mine, keys) = (self.settings().shortcuts.contains_key(s.id), keys::keys_of(at));
        let listening = self.keys.listening == Some(at);
        let mut name = row![container(text(s.what).size(t.s(14.0)).font(uifont::medium()).color(t.foreground)).center_y(t.s(20.0))].spacing(8).width(Length::Fill).align_y(Alignment::Center);
        if mine {
            name = name.push(ui::badge(t, "Custom", t.muted_foreground));
        }
        let mut control = Row::new().spacing(2).align_y(Alignment::Center);
        // What else can be done with them shows while the pointer is over the row.
        if self.keys.over == Some(at) && !listening {
            let act = |name: &str, hint: String, msg: KeysMsg| IconBtn::new(name).small().on(Msg::Keys(msg)).el(t, hint, None, Position::Top);
            control = control.push(mine.then(|| act("rotate-ccw", format!("Back to {}", s.keys().label(COMMAND)), KeysMsg::Reset(at)))).push(keys.is_some().then(|| act("x", "Remove the shortcut".into(), KeysMsg::Clear(at))));
        }
        control = control.push(keys_button(t, keys.as_ref(), listening, move |on| Msg::Keys(KeysMsg::Listen(on.then_some(at)))));
        // Under the caps stands what those of the other rows do.
        let line = container(row![name, control].spacing(32).align_y(Alignment::Center)).padding(iced::Padding { top: 10.0, right: 12.0, bottom: 10.0, left: 16.0 }).width(Length::Fill).id(ui::row_id(s.what));
        let mut body = column![line];
        if let Some((_, clash)) = self.keys.clash.as_ref().filter(|_| listening) {
            let take = clash.row.map(|_| ui::btn("Use it here").small().on(Msg::Keys(KeysMsg::Take)).el(t));
            let why = row![space::horizontal(), text(clash.why.as_str()).size(t.s(12.0)).color(t.error_text)].push(take).spacing(10).align_y(Alignment::Center);
            body = body.push(container(why).padding(iced::Padding { right: 16.0, bottom: 10.0, left: 16.0, ..iced::Padding::ZERO }));
        }
        mouse_area(body).on_enter(Msg::Keys(KeysMsg::Over(at, true))).on_exit(Msg::Keys(KeysMsg::Over(at, false))).into()
    }
}

/// Keys, each on a cap of its own.
fn caps<'a>(t: Tokens, keys: &[String]) -> El<'a> {
    Row::with_children(keys.iter().map(|key| key_cap(t, key))).spacing(6).align_y(Alignment::Center).into()
}

/// The keys of something as a button: a click listens for others (`listen`), and while it does,
/// what to press stands there. Without keys it says what it is for.
pub(crate) fn keys_button<'a>(t: Tokens, keys: Option<&Combo>, listening: bool, listen: impl Fn(bool) -> Msg) -> El<'a> {
    if listening {
        let ask = container(text(format!("Press {COMMAND} or Alt with a key…")).size(t.s(12.0)).color(t.primary_text).wrapping(Wrapping::None)).center_y(t.s(24.0)).padding([0, 8]);
        let ask = ask.style(move |_| surface(fade(t.primary, 0.1), fade(t.primary_text, 0.55), 6.0));
        return row![ask, ui::btn("Cancel").small().ghost().on(listen(false)).el(t)].spacing(6).align_y(Alignment::Center).into();
    }
    match keys {
        Some(keys) => {
            let face = container(caps(t, &keys.caps(COMMAND))).center_y(t.s(24.0)).padding([0, 4]);
            let change = button(face).padding(0).on_press(listen(true)).flat(None, t.accent, t.foreground, 6.0);
            ui::tip(t, change, "Change the shortcut", None, Position::Top)
        }
        None => ui::btn("Set shortcut").small().ghost().icon("keyboard").on(listen(true)).el(t),
    }
}
