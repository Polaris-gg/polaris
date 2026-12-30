//! Ctrl+K also finds what was said in the threads: the messages that have the typed words, and the
//! way to them.

use crate::app::{App, Msg, Page};
use crate::palette::{Command, PaletteMsg, View, typed};
use crate::view::{ago, key_of};
use iced::Task;
use polaris_core::find_said::Search;
use polaris_core::model::Message;
use std::time::Duration;

/// The threads are looked through so long at a time: the window is not kept waiting, and most
/// people's fit into the first.
const STRETCH: Duration = Duration::from_millis(8);

/// The number of a prompt among the texts of a list: a reply goes by its place alone, and only
/// replies can be cited.
pub(crate) const PROMPT: u64 = 1 << 62;

impl App {
    /// Looks for the words in the palette's field: in the thread on screen first, then in the one
    /// used last.
    pub(crate) fn look_for_said(&mut self) -> Task<Msg> {
        let here = self.active_thread.as_deref().filter(|_| self.page == Page::Chat).unwrap_or_default();
        let agents = self.threads_in_sight().into_iter().flat_map(|th| self.store.state.crew(&th.id));
        let mut threads: Vec<String> = agents.map(|agent| agent.id.clone()).collect();
        threads.sort_by_key(|id| id != here);
        let Some(p) = &mut self.palette else { return Task::none() };
        // Words after a `>` look at the actions only.
        let (words, actions) = typed(&p.query);
        p.looks += 1;
        p.said = Search::new(&words, threads).filter(|_| p.view == View::Root && !actions);
        let look = p.looks;
        self.look_on(look)
    }

    /// Another stretch of the look with this number, unless something else was typed since.
    pub(crate) fn look_on(&mut self, look: u64) -> Task<Msg> {
        let Some(search) = self.palette.as_mut().filter(|p| p.looks == look).and_then(|p| p.said.as_mut()) else { return Task::none() };
        search.go_on(&self.store.state.threads, STRETCH);
        if search.ended() { Task::none() } else { Task::done(Msg::Palette(PaletteMsg::LookOn(look))) }
    }

    /// The rows of what was found.
    pub(crate) fn said_rows(&self, search: &Search) -> Vec<Command> {
        let here = self.active_thread.as_deref().filter(|_| self.page == Page::Chat);
        let row = |found: &polaris_core::find_said::Found| {
            let thread = self.thread(&found.thread)?;
            let (icon, who, at) = match thread.messages.get(found.at)? {
                Message::User { at, .. } => ("user-round", "You", at),
                Message::Assistant { at, .. } => ("bot", "Reply", at),
                _ => return None,
            };
            let place = if here == Some(&thread.id) { "this thread" } else { self.thread(self.store.state.lead_of(&thread.id)).map_or("", |lead| lead.title.as_str()) };
            let go = Msg::GoToSaid(found.thread.clone(), found.at, found.words.clone());
            let row = Command::new(icon, &found.line, &[], go).note(format!("{who} in {place}"));
            Some(Command { marks: found.hits.clone(), when: Some(ago(at.unwrap_or(thread.updated_at))), ..row })
        };
        search.found.iter().filter_map(row).collect()
    }

    /// Opens the thread at the message, and marks the words there for a moment.
    pub(crate) fn go_to_said(&mut self, thread: String, at: usize, words: &str) -> Task<Msg> {
        let Some(said) = self.thread(&thread).and_then(|th| th.messages.get(at)) else { return Task::none() };
        let source = at as u64 | if matches!(said, Message::User { .. }) { PROMPT } else { 0 };
        let lead = self.store.state.lead_of(&thread).to_owned();
        self.crew_tab.insert(lead.clone(), thread.clone());
        let open = self.update_inner(Msg::SelectThread(lead));
        self.show_message(&thread, at);
        crate::select::go_to(key_of(&thread), source, words, self.settings().calm);
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::model::ProviderKind;

    #[test]
    fn the_palette_finds_what_was_said() {
        crate::alone::run("said::tests::in_the_app");
    }

    #[ignore = "the_palette_finds_what_was_said runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        let prompt = |text: &str| Message::User { text: text.into(), attachments: vec![], at: Some(5), steer: false };
        let reply = |text: &str| Message::Assistant { text: text.into(), at: None };
        let mut add = |title: &str, at: u64, messages: Vec<Message>| {
            let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
            let thread = app.store.thread_mut(&id).unwrap();
            (thread.title, thread.updated_at, thread.messages) = (title.into(), at, messages.into());
            id
        };
        let old = add("Tides", 10, vec![prompt("When is the tide in?"), reply("The **tide** is in at noon."), reply("Anything else?")]);
        let new = add("Queue", 20, vec![prompt("Mind the tide."), reply("Yes.")]);
        // Another agent in the older one.
        let helper = add("Helper", 5, vec![reply("A tide table is in the docs.")]);
        app.store.thread_mut(&helper).unwrap().lead = Some(old.clone());

        let search = |app: &mut App, words: &str| {
            app.palette = Some(Default::default());
            drop(app.update(Msg::Palette(PaletteMsg::Query(words.into()))));
            let rows = app.palette.as_ref().unwrap().said.as_ref().map(|search| app.said_rows(search)).unwrap_or_default();
            rows.into_iter().map(|row| (row.label, row.note.unwrap(), row.msg)).collect::<Vec<_>>()
        };
        let lines = |rows: &[(String, String, Msg)]| rows.iter().map(|(line, note, _)| format!("{line} | {note}")).collect::<Vec<_>>();

        drop(app.update(Msg::GoHome));
        let rows = search(&mut app, "tide");
        assert_eq!(lines(&rows), ["Mind the tide. | You in Queue", "The tide is in at noon. | Reply in Tides", "When is the tide in? | You in Tides", "A tide table is in the docs. | Reply in Tides"]);
        // Its row opens the thread, on the agent that said it.
        let (.., go) = rows.last().unwrap();
        drop(app.update(go.clone()));
        assert_eq!((app.page == Page::Chat, app.active_thread.as_deref()), (true, Some(helper.as_str())));
        // The thread on screen goes first, and is not named.
        drop(app.update(Msg::GoToSaid(old.clone(), 1, "tide".into())));
        assert_eq!(app.active_thread.as_ref(), Some(&old), "and back on the one it began with");
        let rows = search(&mut app, "Tide");
        assert_eq!(lines(&rows)[..3], ["The tide is in at noon. | Reply in this thread", "When is the tide in? | You in this thread", "Mind the tide. | You in Queue"]);
        // One among the steps of a turn that is folded: it opens.
        let work = Message::Tool { id: "t".into(), name: "Bash".into(), summary: "ls".into(), output: Some(String::new()), is_error: false };
        let folded = [prompt("Clean up"), reply("I look at the anchors first."), work, reply("Clean."), Message::Worked { secs: 90, stopped: false }];
        app.store.thread_mut(&old).unwrap().messages.extend(folded);
        app.md.remove(&old);
        let rows = search(&mut app, "anchors");
        assert_eq!(lines(&rows), ["I look at the anchors first. | Reply in this thread"]);
        let folds = app.expanded.len();
        drop(app.update(rows[0].2.clone()));
        assert_eq!(app.expanded.len(), folds + 1);
        // The rows stand in the list, where Enter picks them.
        search(&mut app, "tide");
        drop(app.update(Msg::Palette(PaletteMsg::Move(-1))));
        let last = app.palette.as_ref().unwrap().at;
        drop(app.update(Msg::Palette(PaletteMsg::Pick(last))));
        assert!(app.palette.is_none());

        // Not after a `>`, not of what is too short, and not what is gone.
        assert_eq!(lines(&search(&mut app, "> tide")), [""; 0]);
        assert_eq!(lines(&search(&mut app, "t")), [""; 0]);
        drop(app.update(Msg::GoToSaid(new, 99, "tide".into())));
        assert_eq!(app.active_thread, Some(old));
    }
}
