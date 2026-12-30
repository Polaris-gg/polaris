//! Sending a message, stopping a turn, and the messages that wait for one to end.

use super::*;

impl App {
    /// The composer's button, or Enter. `mode`: what that does while a turn runs.
    pub(super) fn send(&mut self, mode: polaris_core::queue::Mode) -> Task<Msg> {
        self.send_typed(mode).0
    }

    /// The same, and whether what was typed is in the thread now.
    pub(crate) fn send_typed(&mut self, mode: polaris_core::queue::Mode) -> (Task<Msg>, Sent) {
        let not = |task| (task, Sent::Not);
        let Some(thread_id) = self.active_thread.clone() else { return not(Task::none()) };
        // "Edit from here?" is waiting for its answer: nothing goes out from under it.
        if self.rewind.is_some() {
            return not(Task::none());
        }
        let message = Queued { text: self.editor.text().trim().to_owned(), quotes: self.quotes.clone(), attachments: self.attachments.clone() };
        // A queued message is being rewritten in the composer: sending saves it.
        if self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread_id) {
            let nothing = message == Queued::default();
            return not(if nothing { Task::none() } else { self.queue_end_edit(true) });
        }
        // An agent's questions wait: what is typed is the answer to the one on show, and
        // sending goes on to the next.
        if self.question_of(&thread_id).is_some() {
            return not(self.question_update(QuestionMsg::Advance));
        }
        let (task, sent) = self.send_in(&thread_id, &message, mode);
        // The box clears only once the message is in the thread: a send that fails keeps it.
        if sent != Sent::Not {
            self.editor = text_editor::Content::new();
            self.typed_went = true;
            self.attachments.clear();
            self.quotes.clear();
            self.queue_open |= sent == Sent::Waits;
        }
        (task, sent)
    }

    /// Sends a message in a thread, by the rules of the composer: from there, or from another
    /// device (`link.rs`). `mode`: what that does while a turn runs.
    pub(crate) fn send_in(&mut self, thread_id: &str, message: &Queued, mode: polaris_core::queue::Mode) -> (Task<Msg>, Sent) {
        use polaris_core::queue::Mode;
        let not = |task| (task, Sent::Not);
        let Some(thread) = self.thread(thread_id) else { return not(Task::none()) };
        let words_only = message.quotes.is_empty() && message.attachments.is_empty();
        let nothing = words_only && message.text.is_empty();
        // `/plan` or `/default` alone switches the thread's mode and goes to nobody. (The
        // Electron app looks at this after a waiting plan's answer, so that `/default` typed
        // under a plan would go to the agent as a refinement.)
        if let Some(plan) = polaris_core::plan::standalone(&message.text).filter(|_| words_only && self.plan_offered(thread)) {
            self.plan_mode(thread_id, plan);
            return (Task::none(), Sent::Went);
        }
        // A plan waits for the user's word: words refine it, and nothing typed has it carried
        // out. What has something attached goes as a message of its own.
        let answers = message.attachments.is_empty() && crate::send::plan_answer(!message.text.is_empty(), thread.queue_waits()).is_some();
        if let Some(plan) = self.plan_waiting(thread).filter(|_| answers).cloned() {
            return self.answer_plan(thread_id, &plan, message);
        }
        let running = self.running.contains_key(thread_id);
        if nothing {
            // Nothing to send: the button lets a queue that waits go on (`showResume`).
            return not(if running { Task::none() } else { self.queue_resume(thread_id) });
        }
        // Summing the talk up is a turn of its own: it waits for the one that runs, and what is
        // written while it goes on waits for it.
        let compacts = compaction::offered(thread.provider) && compaction::asked(&message.text, message.quotes.len() + message.attachments.len());
        if compacts && !running && !compaction::possible(thread) {
            self.say(Tone::Info, "There is nothing to compact yet", "");
            return not(Task::none());
        }
        let waits = running && (mode == Mode::Queue || compacts || compaction::is_turn(thread));
        let Some(project) = self.project(&thread.project_id) else { return not(Task::none()) };
        if project.remote.is_some() && !message.attachments.is_empty() {
            self.say(Tone::Warn, "Attachments cannot be sent to another machine yet", "Remove them to send.");
            return not(Task::none());
        }
        if waits || self.scripts.holds(thread_id) {
            // It waits behind the running turn (`QueuedRunsControl.tsx`), in the thread's queue,
            // or until the thread's worktree is set up.
            if let Some(t) = self.store.thread_mut(thread_id) {
                t.queued.push(message.clone());
            }
            self.persist();
            return (Task::none(), Sent::Waits);
        }
        // The replies quoted with it go ahead of the words.
        let prompt = polaris_core::context::with_quotes(&message.quotes, &message.text);
        let (task, went) = self.send_now(thread_id, prompt, message.attachments.clone());
        let waits = self.scripts.holds(thread_id);
        (task, if waits { Sent::Waits } else if went { Sent::Went } else { Sent::Not })
    }

    /// Sends `prompt` in the thread now. Sent while a turn runs, it steers it
    /// (`ComposerPrimaryActions.tsx`): an agent that hears what is said while it works goes on
    /// with it. Any other is stopped where it is and goes on in the same session with what was
    /// said. The turn stays open, so its clock and the files it has changed so far carry over.
    /// `false`: the prompt did not go.
    pub(crate) fn send_now(&mut self, thread_id: &str, prompt: String, attachments: Vec<polaris_core::attachment::Attachment>) -> (Task<Msg>, bool) {
        if self.hears_now(thread_id) {
            let setting = self.reset(thread_id);
            let said = self.as_said(thread_id, &prompt, &attachments).map(|said| provider::Prompt { setting: setting.clone(), ..said });
            if self.steer_tx.get(thread_id).zip(said).is_some_and(|(tx, said)| tx.send(said).is_ok()) {
                if let Some((setup, live)) = setting.zip(self.live.get_mut(thread_id)) {
                    live.runs(setup);
                }
                self.keep_prompt(thread_id, prompt, attachments, now_secs(), true);
                return (Task::none(), true);
            }
        }
        let steer = match self.running.remove(thread_id) {
            Some(h) => {
                h.abort();
                self.companion.cancel(thread_id);
                // What it had written when it was stopped is its reply so far.
                self.stream_end(thread_id);
                true
            }
            None => false,
        };
        // It was given to another agent meanwhile: that one cannot go on with this turn. It ends as
        // if stopped by hand, and the prompt starts one of its own.
        let others = self.live.get(thread_id).zip(self.thread(thread_id)).is_some_and(|(l, t)| !l.who.same(&Who::of(t)));
        let (steer, files) = if steer && others { (false, self.turn_stopped(thread_id)) } else { (steer, Task::none()) };
        let before = self.thread(thread_id).map_or(0, |t| t.messages.len());
        let task = Task::batch([files, self.start_turn_with(thread_id.to_owned(), prompt, attachments, steer)]);
        // Or its worktree is made again first, and it waits in the queue.
        let went = self.thread(thread_id).is_some_and(|t| t.messages.len() > before) || self.scripts.holds(thread_id);
        if steer && !went {
            // It could not go on: the turn that was stopped for it is over, as if stopped by hand.
            let files = self.turn_stopped(thread_id);
            return (Task::batch([task, files]), false);
        }
        (task, went)
    }

    /// Stops the turn that runs in a thread. `None`: none does.
    pub(crate) fn stop_turn(&mut self, thread_id: &str) -> Option<Task<Msg>> {
        self.running.remove(thread_id)?.abort();
        self.companion.cancel(thread_id);
        Some(self.turn_stopped(thread_id))
    }

    /// The turn was stopped by hand: it is over, and what is queued behind it waits for "Resume".
    pub(super) fn turn_stopped(&mut self, thread_id: &str) -> Task<Msg> {
        self.task_stopped(thread_id, "Stopped.");
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.turn_ended(polaris_core::queue::Ended::Stopped);
        }
        self.finish_turn(thread_id, true);
        // What it had done by then stays done.
        Task::batch([self.refresh_git(), self.turn_files(thread_id).unwrap_or_else(Task::none)])
    }

    /// Sends the thread's next queued message, if its turn is over and nothing holds the queue.
    pub(crate) fn queue_next(&mut self, thread_id: &str) -> Task<Msg> {
        if self.running.contains_key(thread_id) || self.scripts.holds(thread_id) {
            return Task::none();
        }
        // The message that goes next is being rewritten: it goes once that is done.
        if self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread_id && e.index == 0) {
            return Task::none();
        }
        let Some(next) = self.store.thread_mut(thread_id).and_then(Thread::next_queued) else { return Task::none() };
        let before = self.thread(thread_id).map_or(0, |t| t.messages.len());
        let prompt = polaris_core::context::with_quotes(&next.quotes, &next.text);
        let task = self.start_turn(thread_id.to_owned(), prompt, next.attachments.clone());
        if self.thread(thread_id).is_some_and(|t| t.messages.len() > before) {
            self.queue_shifted(thread_id, 0);
        } else if self.scripts.holds(thread_id) {
            // It is first in line again, until its worktree is there.
        } else if let Some(t) = self.store.thread_mut(thread_id) {
            // It could not start (the notice says why): it is first in line again, and the queue waits.
            t.requeue(next);
        }
        self.persist();
        task
    }

    /// Message `gone` left the thread's queue: the one being rewritten keeps its place.
    pub(super) fn queue_shifted(&mut self, thread_id: &str, gone: usize) {
        if let Some(e) = self.queue_edit.as_mut().filter(|e| e.thread_id == thread_id && e.index > gone) {
            e.index -= 1;
        }
    }

    /// "Resume": a queue that waits goes on.
    pub(crate) fn queue_resume(&mut self, thread_id: &str) -> Task<Msg> {
        match self.store.thread_mut(thread_id) {
            Some(t) if t.queue_waits() => t.queue_held = false,
            _ => return Task::none(),
        }
        self.queue_next(thread_id)
    }

    /// Ends the rewriting of a queued message. `save`: what the composer holds becomes the
    /// message. Either way the composer gets back what it held before.
    pub(super) fn queue_end_edit(&mut self, save: bool) -> Task<Msg> {
        let Some(edit) = self.queue_edit.take() else { return Task::none() };
        let (text, attachments, quotes) = edit.draft;
        let message = polaris_core::model::Queued {
            text: self.editor.text().trim().to_owned(),
            quotes: std::mem::replace(&mut self.quotes, quotes),
            attachments: std::mem::replace(&mut self.attachments, attachments),
        };
        self.editor = text_editor::Content::with_text(&text);
        if save && let Some(slot) = self.store.thread_mut(&edit.thread_id).and_then(|t| t.queued.get_mut(edit.index)) {
            *slot = message;
        }
        self.persist();
        // It may have been first in line with its turn over: now it goes.
        self.queue_next(&edit.thread_id)
    }

    pub(super) fn queue_update(&mut self, msg: QueueMsg) -> Task<Msg> {
        let Some(id) = self.active_thread.clone() else { return Task::none() };
        match msg {
            QueueMsg::Toggle => self.queue_open = !self.queue_open,
            QueueMsg::Remove(i) => {
                // The one being rewritten has "Cancel" in place of this.
                if self.queue_edit.as_ref().is_some_and(|e| e.thread_id == id && e.index == i) {
                    return Task::none();
                }
                if self.store.thread_mut(&id).and_then(|t| t.unqueue(i)).is_some() {
                    self.queue_shifted(&id, i);
                    self.persist();
                }
            }
            QueueMsg::Steer(i) => {
                if !self.running.contains_key(&id) || self.queue_edit.as_ref().is_some_and(|e| e.thread_id == id && e.index == i) {
                    return Task::none();
                }
                let Some(t) = self.thread(&id) else { return Task::none() };
                let Some(q) = t.queued.get(i).cloned() else { return Task::none() };
                if compaction::is_turn(t) || (compaction::offered(t.provider) && compaction::asked(&q.text, q.quotes.len() + q.attachments.len())) {
                    self.say(Tone::Warn, "Context compaction must run as a separate turn", "Queue it or wait for the active turn to finish.");
                    return Task::none();
                }
                let (task, went) = self.send_now(&id, polaris_core::context::with_quotes(&q.quotes, &q.text), q.attachments);
                if went {
                    if let Some(t) = self.store.thread_mut(&id) {
                        t.unqueue(i);
                    }
                    self.queue_shifted(&id, i);
                }
                self.persist();
                return task;
            }
            QueueMsg::Edit(i) => {
                if self.queue_edit.is_some() {
                    return Task::none();
                }
                let Some(q) = self.thread(&id).and_then(|t| t.queued.get(i).cloned()) else { return Task::none() };
                let draft = (draft_of(&self.editor.text()), std::mem::replace(&mut self.attachments, q.attachments), std::mem::replace(&mut self.quotes, q.quotes));
                self.editor = text_editor::Content::with_text(&q.text);
                self.editor.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                self.queue_edit = Some(QueueEdit { thread_id: id, index: i, draft });
                self.queue_open = true;
                return iced::widget::operation::focus(COMPOSER_ID);
            }
            QueueMsg::CancelEdit => return self.queue_end_edit(false),
            QueueMsg::Move(held, other, after) => {
                let Some(t) = self.store.thread_mut(&id) else { return Task::none() };
                let keys = polaris_core::queue::keys(&t.queued);
                let at = |key: u64| keys.iter().position(|k| *k == key);
                // Said twice, or one of them has gone meanwhile: nothing to do.
                if let (Some(from), Some(to)) = (at(held), at(other))
                    && (from < to) == after
                    && t.move_queued(from, to)
                {
                    if let Some(e) = self.queue_edit.as_mut().filter(|e| e.thread_id == id) {
                        e.index = polaris_core::queue::moved(e.index, from, to);
                    }
                    self.save_soon = true;
                }
            }
        }
        Task::none()
    }
}
