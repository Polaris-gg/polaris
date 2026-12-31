//! Calm mode (`apps/web/src/polaris/calm/`): a quieter look after the Claude app. It wears colors
//! of its own over the chosen theme (`Tokens::calm`), stops what only decorates, and says less:
//! the controls stay, the explanations around them go.

use crate::app::App;
use crate::theme::Tokens;
use crate::uifont::text;
use crate::view::El;
use iced::widget::container;
use polaris_core::model::Thread;

/// The composer of a thread in which nothing was said yet, and of any other one.
pub const HELP: &str = "How can I help?";
pub const REPLY: &str = "Reply…";
/// The dashboard's line while nothing goes on.
pub const QUIET: &str = "What would you like to work on?";
/// The way out of a project, under the question of a new thread.
pub const JUST_CHAT: &str = "or just chat";
/// Said over settings that Calm mode puts to rest.
pub const PAUSED: &str = "Paused while Calm mode is on. Your choices are kept.";

/// The composer's words in Calm mode (`calmPlaceholder`).
pub fn hint(thread: &Thread) -> &'static str {
    if thread.messages.is_empty() { HELP } else { REPLY }
}

impl App {
    pub fn calm(&self) -> bool {
        self.settings().calm
    }

    /// Whether what only decorates stands still: in Calm mode, and without a graphics card (`no_card.rs`).
    pub fn stands_still(&self) -> bool {
        self.calm() || crate::no_card::known()
    }

    /// The first row of a card whose settings rest while Calm mode is on (`CalmPausedNote`).
    pub fn paused_note(&self, t: Tokens) -> Option<El<'_>> {
        self.calm().then(|| container(text(PAUSED).size(t.s(14.0)).color(t.muted_foreground)).padding([12, 16]).into())
    }

    /// What a setting does, or that Calm mode has it at rest.
    pub fn unless_paused(&self, what: &'static str) -> &'static str {
        if self.calm() { PAUSED } else { what }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Flag, Msg, Page};
    use polaris_core::model::{Message, ProviderKind};

    #[test]
    fn calm_mode_has_its_own_look_and_words_and_gives_yours_back() {
        crate::alone::run("calm::tests::in_the_app");
    }

    #[ignore = "calm_mode_has_its_own_look_and_words_and_gives_yours_back runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let app = &mut app;
        app.window = iced::Size::new(1366.0, 768.0);
        let project = app.store.add_project(&work).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        for msg in [Msg::SetTheme("ocean".into()), Msg::Toggle(Flag::Ice)] {
            drop(app.update(msg));
        }
        let before = app.tokens();
        let said = app.composer_hint(app.thread(&id).unwrap());
        assert!(app.paused_note(before).is_none() && app.unless_paused("What it does") == "What it does");

        drop(app.update(Msg::Toggle(Flag::Calm)));
        let t = app.tokens();
        // Its colors in the light or dark of the theme, without the ice; the theme stays chosen.
        assert_eq!((t.background, t.border), (Tokens::calm(t.dark).background, Tokens::calm(t.dark).border));
        assert_eq!((t.dark, t.scale), (before.dark, before.scale));
        assert_eq!((app.settings().theme.as_str(), app.settings().ice), ("ocean", true));
        assert_eq!(app.composer_hint(app.thread(&id).unwrap()), HELP);
        app.store.thread_mut(&id).unwrap().messages.push(Message::User { text: "Hello".into(), attachments: vec![], at: Some(1), steer: false });
        assert_eq!(app.composer_hint(app.thread(&id).unwrap()), REPLY);
        assert!(app.paused_note(t).is_some() && app.unless_paused("What it does") == PAUSED);
        // Each page draws with less on it.
        let mut hand = crate::alone::Hand::new().await;
        for page in [Page::Dashboard, Page::Usage, Page::Chat] {
            app.page = page;
            hand.look(app);
        }
        app.page = Page::Usage;
        drop(app.update(Msg::UsageDetails(true)));
        hand.look(app);

        drop(app.update(Msg::Toggle(Flag::Calm)));
        assert_eq!((app.tokens().background, app.tokens().border), (before.background, before.border));
        app.store.thread_mut(&id).unwrap().messages.clear();
        assert_eq!(app.composer_hint(app.thread(&id).unwrap()), said);
    }
}
