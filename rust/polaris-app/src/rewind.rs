//! "Edit from here" (`polaris_core::rewind`): the dialog that asks whether the files go back too
//! (the Electron app's `AlertDialog` in `ChatView.tsx`), and what the window does once a thread
//! has gone back to before a prompt: the prompt returns to the composer.

use crate::app::{App, COMPOSER_ID, Msg};
use crate::notes::Tone;
use crate::theme::Tokens;
use crate::ui;
use crate::uifont::{self, text};
use crate::view::El;
use iced::widget::{column, row, text_editor};
use iced::Task;
use polaris_core::context::Quote;
use polaris_core::model::Message;
use polaris_core::rewind;
use polaris_core::store::Rewound;
use std::path::PathBuf;

/// The dialog is open for a prompt.
#[derive(Clone, Debug)]
pub struct Rewind {
    pub thread_id: String,
    /// The prompt's place in the thread.
    pub at: usize,
    /// The files are being put back: the dialog waits.
    pub busy: bool,
    /// Why the files could not go back. The dialog stays, for the other answer.
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub enum RewindMsg {
    /// "Edit from here" under a prompt: the thread, and the prompt's place in it.
    Ask(String, usize),
    Close,
    /// One of the dialog's two answers. `true`: the files go back too.
    Go(bool),
    /// The files are back (with the ref that holds the folder as it was), or could not be put
    /// back.
    Restored(Result<String, String>),
}

/// What a prompt gives back to the composer: its quotes, the words that were typed, its files.
/// A plan handed over to be carried out was not typed (`recall::recallable`).
fn given_back(back: &Rewound) -> (Vec<Quote>, &str) {
    let (quotes, words) = polaris_core::context::split_quotes(&back.text);
    (quotes, polaris_core::recall::recallable(words))
}

/// The composer's text with a returned prompt after it (`onRevertToTurnCount`: a blank line
/// between what was typed and what comes back).
fn joined(draft: &str, words: &str) -> String {
    match (draft.trim().is_empty(), words.is_empty()) {
        (_, true) => draft.to_owned(),
        (true, false) => words.to_owned(),
        (false, false) => format!("{}\n\n{words}", draft.trim_end()),
    }
}

impl App {
    /// A thread is going back, with its files: no turn may begin in it meanwhile.
    pub fn rewinding(&self, thread_id: &str) -> bool {
        self.rewind.as_ref().is_some_and(|r| r.busy && r.thread_id == thread_id)
    }

    pub fn rewind_update(&mut self, msg: RewindMsg) -> Task<Msg> {
        match msg {
            RewindMsg::Ask(thread_id, at) => {
                let begins = self.thread(&thread_id).and_then(|t| t.messages.get(at)).is_some_and(Message::is_prompt);
                if !begins || self.active_thread.as_deref() != Some(thread_id.as_str()) {
                    return Task::none();
                }
                if self.running.contains_key(&thread_id) {
                    // The Electron app's words; its button is disabled then too.
                    self.say(Tone::Warn, "Interrupt the current turn before reverting checkpoints", "");
                    return Task::none();
                }
                // The composer holds a queued message that is being rewritten: the prompt that
                // comes back would end up inside it.
                if self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread_id) {
                    self.say(Tone::Warn, "Finish editing the queued message first", "");
                    return Task::none();
                }
                self.rewind = Some(Rewind { thread_id, at, busy: false, error: None });
            }
            RewindMsg::Close => {
                if self.rewind.as_ref().is_some_and(|r| !r.busy) {
                    self.rewind = None;
                }
            }
            RewindMsg::Go(files) => {
                let Some((thread_id, at)) = self.rewind.as_ref().filter(|r| !r.busy).map(|r| (r.thread_id.clone(), r.at)) else { return Task::none() };
                if self.running.contains_key(&thread_id) {
                    return self.rewind_failed("Interrupt the current turn before reverting checkpoints.".into());
                }
                if !files {
                    return self.rewound(&thread_id, at, None);
                }
                match self.files_can_go_back(&thread_id, at) {
                    Err(why) => return self.rewind_failed(why),
                    Ok((dir, sent)) => {
                        self.end_rest(&thread_id);
                        if let Some(r) = &mut self.rewind {
                            (r.busy, r.error) = (true, None);
                        }
                        let work = async move {
                            let done = tokio::task::spawn_blocking(move || rewind::restore(&dir, &thread_id, sent)).await;
                            done.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| format!("{e:#}")))
                        };
                        return Task::perform(work, |r| Msg::Rewind(RewindMsg::Restored(r)));
                    }
                }
            }
            RewindMsg::Restored(Ok(backup)) => {
                let Some((thread_id, at)) = self.rewind.as_ref().map(|r| (r.thread_id.clone(), r.at)) else { return Task::none() };
                return self.rewound(&thread_id, at, Some(backup));
            }
            RewindMsg::Restored(Err(why)) => return self.rewind_failed(why),
        }
        Task::none()
    }

    /// The dialog stays open and says why, so that the other answer is one click away.
    fn rewind_failed(&mut self, why: String) -> Task<Msg> {
        if let Some(r) = &mut self.rewind {
            (r.busy, r.error) = (false, Some(why));
        }
        Task::none()
    }

    /// Where the files of a thread can go back, and the time that names the checkpoint of the
    /// prompt at `at`; or why they cannot.
    fn files_can_go_back(&self, thread_id: &str, at: usize) -> Result<(PathBuf, Option<u64>), String> {
        if !rewind::alone(&self.store.state, thread_id) {
            return Err(rewind::SHARED.into());
        }
        let Some(dir) = self.thread_dir(thread_id) else { return Err(rewind::NO_CHECKPOINT.into()) };
        // What this thread's own agent has going after its turn ends with going back.
        if self.at_work().any(|k| k != thread_id && self.thread_dir(k).as_ref() == Some(&dir)) {
            return Err("Wait for agents in this checkout to finish.".into());
        }
        match self.thread(thread_id).and_then(|t| t.messages.get(at)) {
            Some(Message::User { at: sent, .. }) => Ok((dir, *sent)),
            _ => Err("The message to rewind is no longer available.".into()),
        }
    }

    /// The thread goes back to before the prompt at `at`. `restored`: its files went back first,
    /// and this ref holds the folder as it was.
    fn rewound(&mut self, thread_id: &str, at: usize, restored: Option<String>) -> Task<Msg> {
        let dir = self.thread_dir(thread_id);
        let back = match self.store.rewind_thread(thread_id, at, restored.is_none()) {
            Ok(back) => back,
            Err(e) => return self.rewind_failed(format!("{e:#}")),
        };
        self.rewind = None;
        // Its agent goes on from there in another program.
        self.end_rest(thread_id);
        // What was drawn and kept for the messages that are gone.
        self.md.remove(thread_id);
        self.streams.forget(thread_id);
        self.plan_md.remove(thread_id);
        self.markdown_for(thread_id);
        self.todos.remove(thread_id);
        self.reopen_questions(thread_id);
        self.expanded.retain(|(id, _)| id != thread_id);
        self.changed_folders.retain(|(id, _), _| id != thread_id);
        self.recall = None;
        self.refresh_keyword_offers();
        // Their checkpoints are of no use to anyone now.
        if let Some(dir) = dir {
            let (id, sent) = (thread_id.to_owned(), back.sent.clone());
            std::thread::spawn(move || rewind::forget(&dir, &id, &sent));
        }
        if let Some(backup) = restored {
            self.say(Tone::Good, "Files restored", format!("The folder as it was is saved at {backup}."));
        }
        let focus = self.give_back(thread_id, &back);
        Task::batch([self.refresh_git(), focus])
    }

    /// The prompt returns to the composer of its thread: after what is typed there, with its
    /// quotes and files. A thread that is not on screen gets it into what it keeps for later.
    fn give_back(&mut self, thread_id: &str, back: &Rewound) -> Task<Msg> {
        let (quotes, words) = given_back(back);
        self.fill_composer(thread_id, quotes, back.attachments.clone(), words)
    }

    /// Adds to a thread's composer what is not in it yet: words go after those typed there.
    pub(crate) fn fill_composer(&mut self, thread_id: &str, quotes: Vec<Quote>, files: Vec<polaris_core::attachment::Attachment>, words: &str) -> Task<Msg> {
        let on_screen = self.active_thread.as_deref() == Some(thread_id);
        let (held_quotes, held_files) = if on_screen {
            (&mut self.quotes, &mut self.attachments)
        } else {
            (self.quotes_of.entry(thread_id.to_owned()).or_default(), self.attachments_of.entry(thread_id.to_owned()).or_default())
        };
        for quote in quotes {
            if !held_quotes.contains(&quote) {
                held_quotes.push(quote);
            }
        }
        for file in files {
            if !held_files.iter().any(|f| f.path == file.path) {
                held_files.push(file);
            }
        }
        // While a question waits there, the composer takes the answer to it: what goes into it
        // waits with what was put by.
        let asked = self.questions.contains_key(thread_id);
        if !on_screen || asked {
            if let Some(t) = self.store.thread_mut(thread_id) {
                let text = if asked { &mut t.put_by } else { &mut t.draft };
                *text = joined(text, words);
            }
            self.persist();
            return Task::none();
        }
        let next = joined(&self.editor.text(), words);
        self.editor = text_editor::Content::with_text(&next);
        self.editor.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.draft = next;
        }
        self.persist();
        iced::widget::operation::focus(COMPOSER_ID)
    }

    /// Takes away the checkpoints of threads that are being deleted. Call it while they still
    /// exist: their projects are looked up through them. The checkpoints are refs of the
    /// repository, so the project's folder reaches them also when a thread's worktree is gone.
    pub fn forget_checkpoints(&self, thread_ids: &[String]) {
        let folder = |id: &String| self.thread(id).and_then(|t| self.project(&t.project_id)).filter(|p| p.remote.is_none()).map(|p| p.path.clone());
        let places: Vec<(PathBuf, String)> = thread_ids.iter().filter_map(|id| Some((folder(id)?, id.clone()))).collect();
        if !places.is_empty() {
            std::thread::spawn(move || places.iter().for_each(|(dir, id)| rewind::forget_thread(dir, id)));
        }
    }

    /// "Edit from here?": the chat goes back; the files too, or not.
    pub fn rewind_overlay<'a>(&'a self, t: Tokens, r: &'a Rewind) -> El<'a> {
        let title = text("Edit from here?").size(t.s(20.0)).line_height(1.0).font(uifont::semibold()).color(t.foreground);
        let note = text("Rewind chat to before this message. Your prompt and attachments return to the composer.").size(t.s(14.0)).line_height(20.0 / 14.0).color(t.muted_foreground);
        let mut head = column![title, note].spacing(8);
        if let Some(why) = &r.error {
            head = head.push(text(why.as_str()).size(t.s(13.0)).line_height(18.0 / 13.0).color(t.error_text));
        }
        let free = |msg: RewindMsg| (!r.busy).then_some(Msg::Rewind(msg));
        let buttons = row![
            ui::btn("Cancel").large().on_maybe(free(RewindMsg::Close)).el(t),
            ui::btn(if r.busy { "Reverting files..." } else { "Revert files too" }).danger().large().on_maybe(free(RewindMsg::Go(true))).el(t),
            ui::btn("Revert and keep changes").primary().large().on_maybe(free(RewindMsg::Go(false))).el(t),
        ]
        .spacing(8);
        ui::alert(t, self.window, head, buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::compaction::Compaction;
    use polaris_core::marks::Point;
    use polaris_core::model::ProviderKind;
    use polaris_core::provider::AgentEvent;

    #[test]
    fn an_agent_goes_on_in_a_copy_of_its_session() {
        crate::alone::run("rewind::tests::in_a_copy");
    }

    #[ignore = "an_agent_goes_on_in_a_copy_of_its_session runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_a_copy() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        // A turn with what the agent tells of it. Turns count from one.
        let mut turn = 0;
        let mut go = |app: &mut App, prompt: &str, told: Vec<AgentEvent>| {
            drop(app.start_turn(id.clone(), prompt.into(), vec![]));
            turn += 1;
            for event in told {
                drop(app.update(Msg::Agent(id.clone(), turn, event)));
            }
        };
        let session = |s: &str| AgentEvent::Session(s.into());
        let mark = |s: &str, last: &str| AgentEvent::Mark(Point { session: s.into(), last: last.into() });
        let said = || AgentEvent::Text("Done.".into());
        let of = |app: &App| app.thread(&id).unwrap().clone();
        let marks = |app: &App| of(app).marks.iter().map(|m| (m.at, m.point.session.clone(), m.point.last.clone())).collect::<Vec<_>>();
        let named = |at: usize, s: &str, last: &str| (at, s.to_owned(), last.to_owned());
        // Where the thread's prompts stand, counted from nought.
        let prompt = |app: &App, n: usize| of(app).messages.iter().enumerate().filter(|(_, m)| m.starts_turn()).nth(n).unwrap().0;
        let go_back = |app: &mut App| {
            let at = prompt(app, 1);
            drop(app.rewound(&id, at, None));
            assert_eq!(of(app).back.map(|b| b.to.point.last).as_deref(), Some("b"));
        };

        // Each turn is marked where the agent came last with it.
        go(&mut app, "read it", vec![session("s1"), mark("s1", "a"), mark("s1", "b"), said(), AgentEvent::Done]);
        go(&mut app, "paint it", vec![session("s1"), mark("s1", "c"), said(), AgentEvent::Done]);
        assert_eq!(marks(&app), [named(0, "s1", "b"), named(prompt(&app, 1), "s1", "c")]);

        // Back to before the second. The turn that goes on from there is stopped before the agent
        // took anything in: the next one begins at the same point again.
        go_back(&mut app);
        go(&mut app, "paint it red", vec![session("s2")]);
        drop(app.stop_turn(&id));
        let t = of(&app);
        assert_eq!((t.session_id.as_deref(), t.back.map(|b| b.to.point.last), t.seed.is_some()), (Some("s2"), Some("b".into()), true));
        // This time the copy is there, and the thread goes on with it.
        go(&mut app, "paint it green", vec![session("s3"), mark("s3", "d"), said(), AgentEvent::Done]);
        let t = of(&app);
        assert_eq!((t.session_id.as_deref(), &t.back, &t.seed), (Some("s3"), &None, &None));
        assert_eq!(marks(&app), [named(0, "s1", "b"), named(prompt(&app, 2), "s3", "d")]);

        // Room is made in a copy, where the agent says nothing. That the files hold what was done
        // since then could not go along: the next prompt tells it.
        go_back(&mut app);
        go(&mut app, "/compact", vec![session("s4"), mark("s4", "e"), AgentEvent::Compaction(Compaction::Running), AgentEvent::Compaction(Compaction::Done { before: None, after: None }), AgentEvent::Done]);
        let t = of(&app);
        assert_eq!((t.session_id.as_deref(), &t.back, t.seed.as_deref()), (Some("s4"), &None, Some(polaris_core::context::FILES_KEPT)));
        assert_eq!(marks(&app), [named(0, "s1", "b")], "a copy that ends there would not know it either");
        go(&mut app, "and now", vec![session("s4"), mark("s4", "f"), said(), AgentEvent::Done]);
        assert_eq!((of(&app).seed, marks(&app).len()), (None, 2));
        // The same for an agent that names nothing in such a turn.
        go_back(&mut app);
        go(&mut app, "/compact", vec![session("s5"), AgentEvent::Compaction(Compaction::Done { before: None, after: None }), AgentEvent::Done]);
        assert_eq!((of(&app).session_id.as_deref(), of(&app).back), (Some("s5"), None));
        // One that failed has made no room anywhere.
        go_back(&mut app);
        go(&mut app, "/compact", vec![session("s6"), AgentEvent::Error("not signed in".into()), AgentEvent::Done]);
        assert!(of(&app).back.is_some());
    }

    #[test]
    fn a_prompt_returns_to_the_composer_after_what_is_typed_there() {
        assert_eq!(joined("", "fix the form"), "fix the form");
        assert_eq!(joined("  \n", "fix the form"), "fix the form");
        assert_eq!(joined("half a thought", "fix the form"), "half a thought\n\nfix the form");
        assert_eq!(joined("half a thought\n", "fix the form"), "half a thought\n\nfix the form");
        assert_eq!(joined("half a thought", ""), "half a thought");
        let back = |text: &str| Rewound { text: text.into(), attachments: vec![], at: None, sent: vec![] };
        // Its quotes come back as quotes, its words as words.
        let quoted = back("> Assistant quote:\n> the plan\n\nwhat about step two?");
        assert_eq!(given_back(&quoted), (vec!["the plan".into()], "what about step two?"));
        // A plan that was handed over to be carried out was not typed.
        let handed = back(&polaris_core::plan::implementation_prompt("# Plan"));
        assert_eq!(given_back(&handed), (vec![], ""));
    }
}
