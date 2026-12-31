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
use polaris_core::keywords::{Combo, MAC_COMMAND, cap};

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
            // On a Mac by the names of the signs, too: "cmd+shift+m".
            let name = |cap: &String| [(MAC_COMMAND, "cmd"), ("⌥", "alt"), ("⇧", "shift")].into_iter().find(|(sign, _)| sign == cap).map_or(cap.clone(), |(_, name)| name.to_owned());
            let mut names: Vec<String> = caps.iter().map(name).collect();
            names.sort_by_key(|name| name != "cmd");
            let hay = format!("{what} {} {}", caps.join("+"), names.join("+")).to_lowercase();
            typed.split_whitespace().all(|word| hay.contains(word))
        };
        let own = |keys: &[&str]| keys.iter().map(|key| cap(key, COMMAND).to_owned()).collect::<Vec<_>>();
        let of = |keys: &Combo| keys.caps(COMMAND);
        // While a terminal or a page has the keys, only a few of the app's shortcuts hold.
        let everywhere = || SHORTCUTS.iter().enumerate().filter(|(_, s)| keys::EVERYWHERE.contains(&s.action)).filter_map(|(at, s)| Some((s.what.to_owned(), of(&keys::keys_of(at)?))));
        let terminal = crate::term_keys::OWN.iter().map(|(own, .., what)| ((*what).to_owned(), of(&crate::term_keys::keys(*own)))).chain(everywhere());
        let page = crate::page_keys::OWN.iter().map(|(own, .., what)| ((*what).to_owned(), of(&crate::page_keys::keys(*own)))).chain(everywhere());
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
        let ask = container(text(format!("Press {COMMAND} or {} with a key…", cap("Alt", COMMAND))).size(t.s(12.0)).color(t.primary_text).wrapping(Wrapping::None)).center_y(t.s(24.0)).padding([0, 8]);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keywords::KeywordMsg;
    use polaris_core::keywords::Keyword;
    use polaris_core::model::ProviderKind;

    #[test]
    fn the_keys_of_a_shortcut_can_be_changed() {
        crate::alone::run("keys_view::tests::in_the_app");
    }

    #[ignore = "the_keys_of_a_shortcut_can_be_changed runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        std::fs::create_dir_all(dir.join("harbor")).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&dir.join("harbor")).unwrap();
        let thread = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        let row = |id: &str| SHORTCUTS.iter().position(|s| s.id == id).unwrap();
        let settings = Page::Settings(Section::Keybindings);
        let (sidebar, usage, pin) = (row("sidebar.toggle"), row("usage.open"), row("thread.pin"));
        let page = |app: &mut App, msg: KeysMsg| drop(app.update(Msg::Keys(msg)));
        let with = |keys: &str| format!("{COMMAND}+{keys}");
        let press = |app: &mut App, keys: &str| crate::alone::keys(app, &with(keys), true);
        let label = |row: usize| keys::keys_of(row).map(|keys| keys.label(COMMAND));
        let clash = |app: &App| app.keys.clash.as_ref().map(|(keys, clash)| (keys.label(COMMAND), clash.row));
        drop(app.update(Msg::GoSection(Section::Keybindings)));

        // While a row listens the keys are its answer, and do nothing else.
        page(&mut app, KeysMsg::Listen(Some(sidebar)));
        press(&mut app, "U");
        assert_eq!((clash(&app), app.keys.listening), (Some((keys::said("U"), Some(usage))), Some(sidebar)));
        assert!(app.page == settings && label(sidebar) == Some(keys::said("B")));
        // What a text field does with them nobody can give up. The next ones may be free.
        press(&mut app, "C");
        assert_eq!(clash(&app), Some((keys::said("C"), None)));
        page(&mut app, KeysMsg::Take);
        assert_eq!((clash(&app), app.keys.listening, label(sidebar)), (None, Some(sidebar), Some(keys::said("B"))));
        press(&mut app, "U");
        page(&mut app, KeysMsg::Take);
        assert_eq!((app.keys.listening, label(sidebar), label(usage)), (None, Some(keys::said("U")), None));
        let closed = app.sidebar_closed;
        press(&mut app, "B");
        assert_eq!(app.sidebar_closed, closed, "they do nothing any more");
        press(&mut app, "U");
        assert!(app.sidebar_closed != closed && app.page == settings);

        // The row that gave them up asks for them again. Escape leaves things as they are.
        page(&mut app, KeysMsg::Reset(usage));
        assert_eq!((clash(&app), app.keys.listening), (Some((keys::said("U"), Some(sidebar))), Some(usage)));
        crate::alone::keys(&mut app, "escape", false);
        assert_eq!((app.keys.listening, app.page, label(usage)), (None, settings, None));
        page(&mut app, KeysMsg::Reset(sidebar));
        page(&mut app, KeysMsg::Reset(usage));
        assert_eq!((label(sidebar), label(usage)), (Some(keys::said("B")), Some(keys::said("U"))));
        assert!(app.settings().shortcuts.is_empty(), "all as they came");

        // A function key does without another key, but not while something else has a use for it.
        page(&mut app, KeysMsg::Listen(Some(usage)));
        crate::alone::keys(&mut app, "f9", false);
        assert_eq!(label(usage).as_deref(), Some("F9"));
        crate::alone::keys(&mut app, "f9", true);
        assert_eq!(app.page, settings);
        crate::alone::keys(&mut app, "f9", false);
        assert_eq!(app.page, Page::Usage);
        page(&mut app, KeysMsg::Clear(pin));
        assert_eq!(label(pin), None);

        // The next start has them.
        app.store.save().unwrap();
        keys::bind(&Default::default(), &[]);
        assert_eq!(label(usage), Some(keys::said("U")));
        let (mut app, _) = App::new();
        assert_eq!((label(usage).as_deref(), label(pin)), (Some("F9"), None));

        // All go back with a second press, unless something else was done in between.
        page(&mut app, KeysMsg::ResetAll);
        page(&mut app, KeysMsg::Over(pin, true));
        assert!(app.keys.sure && app.settings().shortcuts.len() == 2);
        page(&mut app, KeysMsg::Listen(None));
        page(&mut app, KeysMsg::ResetAll);
        assert_eq!(app.settings().shortcuts.len(), 2);
        page(&mut app, KeysMsg::ResetAll);
        assert_eq!((app.settings().shortcuts.len(), label(usage), label(pin)), (0, Some(keys::said("U")), Some(keys::said("Shift+P"))));

        // A keyword that had the keys before the app came to use them keeps them.
        drop(app.update(Msg::SelectThread(thread)));
        app.store.state.settings.keywords_on = true;
        app.store.state.settings.keywords.push(Keyword { text: "the outer pier".into(), shortcut: Some(Combo::of("p", true, false, true)) });
        app.persist();
        assert_eq!(label(pin), None);
        crate::alone::keys(&mut app, &with("Shift+P"), false);
        assert_eq!(app.editor.text().trim(), "the outer pier");
        page(&mut app, KeysMsg::Reset(pin));
        assert_eq!(clash(&app), Some((keys::said("Shift+P"), None)));
        // Another page ends the listening.
        drop(app.update(Msg::GoHome));
        assert!(app.keys.listening.is_none() && app.keys.clash.is_none());
        drop(app.update(Msg::Keyword(KeywordMsg::Remove(0))));
        assert_eq!(label(pin), Some(keys::said("Shift+P")));
    }

    #[test]
    fn the_page_shows_what_is_sought() {
        crate::alone::run("keys_view::tests::on_the_page");
    }

    #[ignore = "the_page_shows_what_is_sought runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn on_the_page() {
        if crate::alone::folder().is_none() {
            return;
        }
        let (mut app, _) = App::new();
        app.window = iced::Size::new(1366.0, 768.0);
        let mut hand = crate::alone::Hand::new().await;
        drop(app.update(Msg::GoSection(Section::Keybindings)));
        let mut found = |app: &App| SHORTCUTS.iter().filter(|s| hand.find(app, &[ui::row_id(s.what)]).is_some()).map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(found(&app).len(), SHORTCUTS.len(), "the composer's own is among those of the fields");
        // By what they do, or by their keys.
        for (typed, rows) in [("PIN thread", &["thread.pin"][..]), ("shift+m", &["modelPicker.toggle"]), ("nothing like it", &[])] {
            drop(app.update(Msg::Keys(KeysMsg::Search(Some(typed.into())))));
            assert_eq!(found(&app), rows, "{typed}");
        }
        // A field left empty closes.
        drop(app.update(Msg::Keys(KeysMsg::SearchLeft)));
        assert!(app.keys.search.is_some());
        drop(app.update(Msg::Keys(KeysMsg::Search(Some(" ".into())))));
        drop(app.update(Msg::Keys(KeysMsg::SearchLeft)));
        assert!(app.keys.search.is_none());
    }
}
