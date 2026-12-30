//! The files a turn changed. The folder is recorded as the turn begins and as it ends
//! (`rewind.rs`), off the window's thread, and what differs goes on a card in the turn's answer
//! (`CheckpointCaptureService.ts` in the Electron app, which records a stopped turn too).

use crate::app::*;
use crate::panel::Surface;
use iced::Task;
use polaris_core::git;
use polaris_core::model::*;
use polaris_core::provider::GateKey;
use polaris_core::queue::{Ended, ended};
use polaris_core::rewind;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

/// The lines that are not committed in a folder, by file: added and removed.
pub type Picture = HashMap<String, (usize, usize)>;

/// How long a turn waits for that.
const PICTURE_LIMIT: Duration = Duration::from_secs(5);

/// So many files or lines are much for a turn: its changes may open by themselves.
const MANY: (usize, usize) = (3, 50);

/// What a turn changed, once somebody looked.
#[derive(Clone, Debug)]
pub struct Changed {
    pub thread: String,
    /// When its prompt went.
    pub sent: u64,
    /// Another agent worked in the folder at the same time.
    pub shared: bool,
    pub files: Vec<FileChange>,
}

/// Records `dir` before the turn of `checkpoint` begins. Where that cannot be done (it is no
/// repository of its own, or a very big one), this is what is not committed there, to compare with
/// at the end.
pub async fn begin(dir: PathBuf, checkpoint: String) -> Option<Picture> {
    if rewind::capture_before(dir.clone(), checkpoint, rewind::CAPTURE_LIMIT).await {
        return None;
    }
    let look = tokio::task::spawn_blocking(move || git::snapshot(&dir));
    tokio::time::timeout(PICTURE_LIMIT, look).await.ok()?.ok()
}

/// When the last turn of a thread began.
pub fn last_sent(messages: &[Message]) -> Option<u64> {
    messages.iter().rfind(|m| m.starts_turn())?.began()
}

/// The turn that began at `sent`, with its prompt, or with what stands in its place.
pub fn turn_of(messages: &[Message], sent: u64) -> Option<Range<usize>> {
    let start = messages.iter().rposition(|m| m.began() == Some(sent))?;
    let end = messages[start + 1..].iter().position(Message::starts_turn).map_or(messages.len(), |n| start + 1 + n);
    Some(start..end)
}

/// Puts the files on their card in the turn of `sent`: on the one that was kept free for them, or
/// on a new one at the end (`true`). A turn that has left the talk, or has another one behind it
/// already, gets none.
fn put(messages: &mut Vec<Message>, sent: u64, files: Vec<FileChange>) -> Option<bool> {
    let turn = turn_of(messages, sent)?;
    if let Some(free) = messages[turn.clone()].iter_mut().find(|m| m.is_blank()) {
        *free = Message::Changes { files };
        return Some(false);
    }
    (turn.end == messages.len()).then(|| messages.push(Message::Changes { files })).map(|()| true)
}

impl App {
    /// Records a thread's folder as it is when a turn begins there, off the window's thread: for
    /// "Edit from here" (`rewind.rs`), and to know what the turn changed. `began`: when that is.
    /// `key`: the turn's prompt waits for it.
    pub(crate) fn record(&self, thread_id: &str, began: u64, key: Option<GateKey>) -> Task<Msg> {
        let Some(dir) = self.thread_dir(thread_id) else { return Task::none() };
        let (id, name) = (thread_id.to_owned(), rewind::checkpoint_of(thread_id, began));
        let look = async move {
            let picture = begin(dir, name).await;
            if let Some(key) = key {
                key.open();
            }
            picture
        };
        Task::perform(look, |picture| picture).and_then(move |picture| Task::done(Msg::TurnPicture(id.clone(), began, picture)))
    }

    /// A turn begins where other agents are at work, too: whose changes are whose goes by what
    /// each of them did.
    pub(crate) fn share_folder(&mut self, thread_id: &str) {
        let project = |id: &str| self.thread(id).map(|t| t.project_id.as_str());
        let others: Vec<String> = self.at_work().filter(|id| *id != thread_id && project(id) == project(thread_id)).cloned().collect();
        if !others.is_empty() {
            self.shared_turns.insert(thread_id.to_owned());
        }
        self.shared_turns.extend(others.into_iter().filter(|id| self.running.contains_key(id)));
    }

    /// The thread's turn is over: its folder is recorded once more, and compared
    /// ([`Msg::TurnChanges`]). `None`: the folder is not on this computer.
    pub(crate) fn turn_files(&mut self, thread_id: &str) -> Option<Task<Msg>> {
        let before = self.snapshots.remove(thread_id);
        let shared = self.shared_turns.remove(thread_id);
        let dir = self.thread_dir(thread_id)?;
        let sent = last_sent(&self.thread(thread_id)?.messages)?;
        let thread = thread_id.to_owned();
        self.ending.insert((thread.clone(), sent));
        let look = async move {
            let files = match before {
                None => rewind::capture_after(dir, &thread, sent, rewind::CAPTURE_LIMIT).await,
                Some(before) => tokio::task::spawn_blocking(move || git::delta(&before, &git::snapshot(&dir))).await.ok(),
            };
            Changed { thread, sent, shared, files: files.unwrap_or_default() }
        };
        Some(Task::perform(look, Msg::TurnChanges))
    }

    /// A prompt starts a turn while the files of the one before it are still being read: their
    /// card gets its place now, ahead of the prompt.
    pub(crate) fn keep_files_place(&mut self, thread_id: &str) {
        let Some(t) = self.store.thread_mut(thread_id) else { return };
        if last_sent(&t.messages).is_some_and(|sent| self.ending.contains(&(thread_id.to_owned(), sent))) {
            t.messages.push(Message::Changes { files: vec![] });
            self.md.entry(thread_id.to_owned()).or_default().push(None);
        }
    }

    pub(crate) fn turn_changed(&mut self, changed: Changed) -> Task<Msg> {
        let Changed { thread, sent, shared, files } = changed;
        self.ending.remove(&(thread.clone(), sent));
        let mut much = false;
        // Its card tells whose the files are in a folder that threads share.
        if let Some(project) = self.thread(&thread).map(|t| t.project_id.clone()) {
            self.combined.stale(&project);
        }
        if let Some(t) = self.store.thread_mut(&thread)
            && let Some(turn) = turn_of(&t.messages, sent)
        {
            // With other agents in the folder at the same time, keep the files this turn's own tool calls touched.
            let summaries: Vec<&str> = t.messages[turn].iter().filter_map(|m| if let Message::Tool { summary, .. } = m { Some(summary.as_str()) } else { None }).collect();
            let files = polaris_core::team::own_changes(files, &summaries, shared);
            much = files.len() >= MANY.0 || files.iter().map(|f| f.added + f.removed).sum::<usize>() >= MANY.1;
            if !files.is_empty() {
                if put(&mut t.messages, sent, files) == Some(true) {
                    self.md.entry(thread.clone()).or_default().push(None);
                }
                self.persist();
            }
        }
        self.open_changes(&thread, much);
        // The turn is whole now: what waited behind it goes.
        self.queue_next(&thread)
    }

    fn panel_now(&self) -> (bool, Option<Surface>) {
        (self.settings().show_right_panel, self.panel.active)
    }

    /// What the panel shows as a turn begins: what is picked there later stands when it ends.
    pub(crate) fn note_panel(&mut self, thread_id: &str) {
        self.panel_before.insert(thread_id.to_owned(), self.panel_now());
    }

    /// "Proactive panels": the changes open beside the chat on screen after a turn that did `much`.
    fn open_changes(&mut self, thread_id: &str, much: bool) {
        let untouched = self.panel_before.remove(thread_id) == Some(self.panel_now());
        let in_sight = self.page == Page::Chat && self.popup.is_none() && self.active_thread.as_deref() == Some(thread_id);
        let well = self.thread(thread_id).is_some_and(|t| ended(&t.messages) == Ended::Done);
        if much && self.settings().proactive_panels && untouched && in_sight && well && self.panel_has_room() {
            self.diff_opened();
            self.show_surface(Surface::Diff);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::provider::AgentEvent;

    fn prompt(at: u64, steer: bool) -> Message {
        Message::User { text: "do it".into(), attachments: vec![], at: Some(at), steer }
    }

    fn say() -> Message {
        Message::Assistant { text: "done".into(), at: None }
    }

    #[test]
    fn much_that_was_changed_opens_by_itself() {
        crate::alone::run("turn_files::tests::in_the_app");
    }

    #[ignore = "`much_that_was_changed_opens_by_itself` runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        (app.page, app.active_thread, app.window) = (Page::Chat, Some(id.clone()), iced::Size::new(1600.0, 900.0));
        app.store.state.settings.show_right_panel = false;
        let turns = std::cell::Cell::new(0);
        // A turn that changes `count` files; `meanwhile` is what you do while it runs.
        let turn = |app: &mut App, lines: usize, count: usize, last: AgentEvent, meanwhile: fn(&mut App)| {
            drop(app.start_turn(id.clone(), "do it".into(), vec![]));
            turns.set(turns.get() + 1);
            let n = turns.get();
            drop(app.update(Msg::Agent(id.clone(), n, last)));
            meanwhile(app);
            drop(app.update(Msg::Agent(id.clone(), n, AgentEvent::Done)));
            let sent = last_sent(&app.thread(&id).unwrap().messages).unwrap();
            let files = (0..count).map(|i| FileChange { path: format!("{i}.txt"), added: lines, removed: 0 }).collect();
            drop(app.update(Msg::TurnChanges(Changed { thread: id.clone(), sent, shared: false, files })));
            let open = app.settings().show_right_panel && app.panel.active == Some(Surface::Diff);
            app.store.state.settings.show_right_panel = false;
            (app.panel.tabs, app.panel.active) = (vec![], None);
            open
        };
        let said = || AgentEvent::Text("Done.".into());
        let nothing = |_: &mut App| {};
        assert!(!turn(&mut app, 60, 4, said(), nothing), "it is off at first");
        drop(app.update(Msg::Toggle(Flag::ProactivePanels)));
        assert!(!turn(&mut app, 10, 2, said(), nothing), "that is not much");
        assert!(turn(&mut app, 1, 3, said(), nothing) && turn(&mut app, 50, 1, said(), nothing));
        assert!(!turn(&mut app, 60, 4, AgentEvent::Error("no".into()), nothing), "it failed");
        assert!(!turn(&mut app, 60, 4, said(), |app| app.panel.open(Surface::Files)), "something else was picked meanwhile");
        assert!(!turn(&mut app, 60, 4, said(), |app| app.page = Page::Dashboard), "it is not on screen");
        app.page = Page::Chat;
        app.window.width = 700.0;
        assert!(!turn(&mut app, 60, 4, said(), nothing), "there is no room");
    }

    fn files(path: &str) -> Vec<FileChange> {
        vec![FileChange { path: path.into(), added: 1, removed: 0 }]
    }

    /// The talk in short: `2` is a prompt sent then, `b` a card with that file, `-` a free one.
    fn read(talk: &[Message]) -> String {
        let word = |m: &Message| match m {
            Message::User { at, .. } => at.unwrap_or_default().to_string(),
            Message::Changes { files } => files.first().map_or("-".into(), |f| f.path.clone()),
            _ => ".".into(),
        };
        talk.iter().map(word).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn the_files_go_to_their_own_turn() {
        let mut talk = vec![prompt(1, false), say(), prompt(2, false), prompt(3, true), say()];
        assert_eq!((last_sent(&talk), turn_of(&talk, 1), turn_of(&talk, 2), turn_of(&talk, 3)), (Some(2), Some(0..2), Some(2..5), None));
        // The last turn's go to the end.
        assert_eq!(put(&mut talk, 2, files("b")), Some(true));
        assert_eq!(read(&talk), "1 . 2 3 . b");
        // The next prompt went before they were there: it left a place for them.
        talk.extend([prompt(4, false), say(), Message::Changes { files: vec![] }, prompt(5, false)]);
        assert_eq!(put(&mut talk, 4, files("c")), Some(false));
        assert_eq!(read(&talk), "1 . 2 3 . b 4 . c 5");
        // Without a place, and once the prompt is gone, they are let go of. The others keep theirs.
        assert_eq!((put(&mut talk, 1, files("d")), put(&mut talk, 9, files("d"))), (None, None));
        assert_eq!(read(&talk), "1 . 2 3 . b 4 . c 5");
        assert_eq!((last_sent(&[]), last_sent(&[say()])), (None, None));
        // A turn that the agent began itself has its own, too.
        talk.push(polaris_core::background::notice(&talk, &[], 6));
        assert_eq!(put(&mut talk, 6, files("e")), Some(true));
        assert_eq!((last_sent(&talk), read(&talk)), (Some(6), "1 . 2 3 . b 4 . c 5 . e".into()));
    }
}
