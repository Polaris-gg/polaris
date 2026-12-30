//! What agents ask: approvals and questions, and the answers being written.

use super::*;

impl App {
    /// The turn of this thread is over or gone: so is what it waited on. What its agent wants to
    /// know without waiting for it stays.
    pub(crate) fn forget_asks(&mut self, thread_id: &str) {
        self.asks_kept(thread_id, |ask| ask.later);
        self.answered.retain(|(thread, _)| thread != thread_id);
        self.answer_tx.remove(thread_id);
        self.steer_tx.remove(thread_id);
        self.sync_questions(thread_id);
    }

    pub(super) fn asks_kept(&mut self, thread_id: &str, keep: impl Fn(&provider::Ask) -> bool) {
        if let Some(list) = self.asks.get_mut(thread_id) {
            list.retain(keep);
            if list.is_empty() {
                self.asks.remove(thread_id);
            }
        }
    }

    /// Puts the questions that a thread keeps open to the user: when Polaris starts, and when
    /// the thread went back and may have fewer.
    pub(crate) fn reopen_questions(&mut self, thread_id: &str) {
        let open: Vec<_> = self.thread(thread_id).into_iter().flat_map(|t| &t.open_questions).map(polaris_core::questions::Open::ask).collect();
        self.asks_kept(thread_id, |ask| !ask.later);
        if !open.is_empty() {
            self.asks.entry(thread_id.to_owned()).or_default().extend(open);
        }
        self.sync_questions(thread_id);
    }

    /// Questions whose agent does not wait for the answer are over, answered or not: those of
    /// the request `id`, or all of the thread.
    pub(crate) fn close_questions(&mut self, thread_id: &str, id: Option<&str>) {
        let over = |ask: &str| id.is_none_or(|id| id == ask);
        let Some(t) = self.store.thread_mut(thread_id).filter(|t| t.open_questions.iter().any(|q| over(&q.id))) else { return };
        t.open_questions.retain(|q| !over(&q.id));
        self.asks_kept(thread_id, |ask| !ask.later || !over(&ask.id));
        self.sync_questions(thread_id);
        self.persist();
    }

    /// Whether a request was answered already, and its agent has not taken that in yet.
    pub fn is_answered(&self, thread_id: &str, ask_id: &str) -> bool {
        self.answered.iter().any(|(thread, ask)| thread == thread_id && ask == ask_id)
    }

    /// Answers what a thread's agent asks. All answers take this way, those given here and those
    /// of other devices (`link.rs`), and the first one counts. `false`: it was answered already,
    /// nobody waits for it any more, or the message it makes did not go.
    pub(crate) fn answer_ask(&mut self, thread_id: &str, id: &str, decision: provider::Decision, answers: Vec<(String, String)>) -> (Task<Msg>, bool) {
        let ask = self.asks.get(thread_id).and_then(|asks| asks.iter().find(|a| a.id == id)).filter(|_| !self.is_answered(thread_id, id)).cloned();
        let Some(ask) = ask else { return (Task::none(), false) };
        if ask.later {
            // Its agent went on: it is told as the user would tell it, as soon as it can listen.
            let message = Queued { text: polaris_core::questions::message(&answers), ..Default::default() };
            let mode = if self.hears_now(thread_id) { polaris_core::queue::Mode::Steer } else { polaris_core::queue::Mode::Queue };
            let (task, sent) = self.send_in(thread_id, &message, mode);
            if sent != Sent::Not {
                if let Some(t) = self.store.thread_mut(thread_id)
                    && polaris_core::questions::note(t, &ask, answers)
                {
                    self.md.entry(thread_id.to_owned()).or_default().push(None);
                }
                self.close_questions(thread_id, Some(id));
            }
            return (task, sent != Sent::Not);
        }
        let answer = provider::Answer { id: id.to_owned(), decision, answers: answers.clone() };
        if !self.answer_tx.get(thread_id).is_some_and(|tx| tx.send(answer).is_ok()) {
            return (Task::none(), false);
        }
        self.answered.insert((thread_id.to_owned(), id.to_owned()));
        if ask.kind == provider::AskKind::Questions {
            // What was asked and answered stays in the timeline, at the step that asked.
            if let Some(t) = self.store.thread_mut(thread_id)
                && polaris_core::questions::note(t, &ask, answers)
            {
                self.md.entry(thread_id.to_owned()).or_default().push(None);
            }
            self.persist();
        }
        (Task::none(), true)
    }

    /// Folds the list of steps over a thread's composer, if it is the unfolded one.
    pub(super) fn fold_tasks(&mut self, thread_id: &str) {
        if self.tasks_open.as_deref() == Some(thread_id) {
            self.tasks_open = None;
        }
    }

    /// What a thread's agent waits for from the user, as the lists of threads tell it: leave
    /// to act comes before questions (`resolveThreadStatusPill`).
    pub fn waits_for(&self, thread_id: &str) -> Option<crate::sidebar::Status> {
        use polaris_core::provider::AskKind;
        let asks = self.asks.get(thread_id)?;
        Some(if asks.iter().any(|a| a.kind != AskKind::Questions) { crate::sidebar::Status::Approval } else { crate::sidebar::Status::Input })
    }

    /// The request for leave that is put to the user in a thread: the first one. Leave comes
    /// before questions, as in the Electron app.
    pub fn approval_ask(&self, thread_id: &str) -> Option<&polaris_core::provider::Ask> {
        self.asks.get(thread_id)?.iter().find(|a| a.kind != polaris_core::provider::AskKind::Questions)
    }

    /// The request whose questions wait for the user in a thread, with the answers given so far.
    pub fn question_of(&self, thread_id: &str) -> Option<(&polaris_core::provider::Ask, &QuestionState)> {
        let ask = self.asks.get(thread_id)?.first().filter(|_| self.approval_ask(thread_id).is_none())?;
        Some((ask, self.questions.get(thread_id).filter(|q| q.id == ask.id)?))
    }

    /// The unsent text of a thread, wherever it is kept: behind a queued message that is being
    /// rewritten, in the composer if the thread is the one on show, or with the thread.
    pub(super) fn draft_text(&self, thread_id: &str) -> String {
        if let Some(edit) = self.queue_edit.as_ref().filter(|e| e.thread_id == thread_id) {
            edit.draft.0.clone()
        } else if self.active_thread.as_deref() == Some(thread_id) {
            draft_of(&self.editor.text())
        } else {
            self.thread(thread_id).map(|t| t.draft.clone()).unwrap_or_default()
        }
    }

    pub(super) fn set_draft_text(&mut self, thread_id: &str, text: &str) {
        if self.draft_text(thread_id) == text {
            return;
        }
        if let Some(edit) = self.queue_edit.as_mut().filter(|e| e.thread_id == thread_id) {
            edit.draft.0 = text.to_owned();
            return;
        }
        if self.active_thread.as_deref() == Some(thread_id) {
            self.editor = text_editor::Content::with_text(text);
            self.editor.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
        }
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.draft = text.to_owned();
            self.save_soon = true;
        }
    }

    /// Keeps the answers in the making in step with what a thread's agent asks. While its
    /// questions wait the composer takes the answer: what stood there is put by, and comes
    /// back when the questions are over, or something else is asked before them.
    pub(super) fn sync_questions(&mut self, thread_id: &str) {
        use polaris_core::provider::AskKind;
        let asks = self.asks.get(thread_id).map_or(&[][..], Vec::as_slice);
        self.questions_aside.retain(|(thread, id), _| thread != thread_id || asks.iter().any(|a| a.id == *id));
        let now = asks.first().filter(|a| a.kind == AskKind::Questions && self.approval_ask(thread_id).is_none()).cloned();
        if self.questions.get(thread_id).map(|q| &q.id) == now.as_ref().map(|a| &a.id) {
            return;
        }
        if let Some(mut gone) = self.questions.remove(thread_id) {
            let mut typed = self.draft_text(thread_id);
            // They still wait: the answers given so far come back with them.
            if let Some(ask) = self.asks.get(thread_id).and_then(|asks| asks.iter().find(|a| a.id == gone.id)) {
                let at = gone.draft.at(&ask.questions);
                if !ask.questions.get(at).is_some_and(|q| q.choices_only) {
                    gone.draft.set_custom(at, &std::mem::take(&mut typed));
                }
                self.questions_aside.insert((thread_id.to_owned(), gone.id), gone.draft);
            }
            // An answer that was still being typed stays, behind the text that was put by.
            let put_by = self.store.thread_mut(thread_id).map(|t| std::mem::take(&mut t.put_by)).unwrap_or_default();
            self.set_draft_text(thread_id, &polaris_core::questions::carry(&put_by, &typed));
        }
        if let Some(ask) = now {
            let draft = self.questions_aside.remove(&(thread_id.to_owned(), ask.id.clone())).unwrap_or_else(|| polaris_core::questions::Draft::new(&ask.questions));
            self.put_by(thread_id);
            let answer = draft.custom(draft.at(&ask.questions)).to_owned();
            self.set_draft_text(thread_id, &answer);
            self.questions.insert(thread_id.to_owned(), QuestionState { id: ask.id, draft, folded: None });
        }
    }

    /// Puts what stands in a thread's composer by, behind what was put by before.
    pub(super) fn put_by(&mut self, thread_id: &str) {
        let text = self.draft_text(thread_id);
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.put_by = polaris_core::questions::carry(&t.put_by, &text);
        }
        self.set_draft_text(thread_id, "");
    }

    /// While an agent's questions wait, what is typed in the composer is the answer to the
    /// one on show: words put its picked options aside (`setPendingUserInputCustomAnswer`).
    pub(super) fn question_typed(&mut self) {
        let Some(thread_id) = self.active_thread.clone() else { return };
        if self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread_id) {
            return;
        }
        let Some(at) = self.question_of(&thread_id).filter(|(ask, _)| !self.is_answered(&thread_id, &ask.id)).map(|(ask, q)| q.draft.at(&ask.questions)) else { return };
        // A question that takes only its options takes no words.
        if self.question_of(&thread_id).is_some_and(|(ask, _)| ask.questions.get(at).is_some_and(|q| q.choices_only)) {
            return;
        }
        let typed = draft_of(&self.editor.text());
        if let Some(q) = self.questions.get_mut(&thread_id) {
            q.draft.set_custom(at, &typed);
        }
    }

    /// A digit typed outside any field picks that option of the question on show. Folded
    /// away, the numbers are not in sight and pick nothing.
    pub(super) fn question_digit(&self, typed: &str) -> Option<QuestionMsg> {
        let thread_id = self.active_thread.as_deref().filter(|_| self.page == Page::Chat && !self.popup_held() && !self.modal_open())?;
        let (ask, q) = self.question_of(thread_id)?;
        let at = q.draft.at(&ask.questions);
        let option = polaris_core::questions::digit(typed, ask.questions.get(at)?.options.len()).filter(|_| q.folded != Some(at))?;
        Some(QuestionMsg::Pick(ask.id.clone(), option))
    }

    pub(super) fn question_update(&mut self, msg: QuestionMsg) -> Task<Msg> {
        let (thread_id, msg) = match msg {
            QuestionMsg::AutoAdvance(thread_id, id, place) => {
                let on_show = self.question_of(&thread_id).is_some_and(|(ask, q)| ask.id == id && q.draft.at(&ask.questions) == place);
                if !on_show {
                    return Task::none();
                }
                (thread_id, QuestionMsg::Advance)
            }
            other => match self.active_thread.clone() {
                Some(thread_id) => (thread_id, other),
                None => return Task::none(),
            },
        };
        let Some((ask, state)) = self.question_of(&thread_id) else { return Task::none() };
        // The answers went already: nothing changes them.
        if self.is_answered(&thread_id, &ask.id) {
            return Task::none();
        }
        let (ask, mut state) = (ask.clone(), state.clone());
        let at = state.draft.at(&ask.questions);
        let typed = self.draft_text(&thread_id);
        let mut then = Task::none();
        match msg {
            QuestionMsg::Pick(id, option) => {
                let Some(q) = ask.questions.get(at).filter(|_| id == ask.id) else { return Task::none() };
                let Some(label) = q.options.get(option).map(|o| o.label.clone()) else { return Task::none() };
                state.draft.toggle(&ask.questions, at, &label);
                // Words typed as the answer give way to the option, and are kept for later.
                self.put_by(&thread_id);
                if !q.multi {
                    // The one option is the answer: the next question comes by itself.
                    let (thread_id, id) = (thread_id.clone(), ask.id.clone());
                    then = Task::perform(tokio::time::sleep(std::time::Duration::from_millis(200)), move |_| Msg::Question(QuestionMsg::AutoAdvance(thread_id.clone(), id.clone(), at)));
                }
            }
            QuestionMsg::Advance => {
                state.draft.set_custom(at, &typed);
                if !state.draft.can_advance(&ask.questions) {
                    return Task::none();
                }
                if !state.draft.is_last(&ask.questions) {
                    state.draft.index = at + 1;
                    state.folded = None;
                    let next = state.draft.custom(at + 1).to_owned();
                    self.set_draft_text(&thread_id, &next);
                } else if let Some(answers) = state.draft.answers(&ask.questions) {
                    self.set_draft_text(&thread_id, "");
                    let (task, went) = self.answer_ask(&thread_id, &ask.id, provider::Decision::Approve, answers);
                    if !went {
                        self.set_draft_text(&thread_id, &typed);
                    }
                    then = task;
                }
            }
            QuestionMsg::Previous => {
                if at == 0 {
                    return Task::none();
                }
                state.draft.set_custom(at, &typed);
                state.draft.index = at - 1;
                state.folded = None;
                let before = state.draft.custom(at - 1).to_owned();
                self.set_draft_text(&thread_id, &before);
            }
            QuestionMsg::Fold => state.folded = if state.folded == Some(at) { None } else { Some(at) },
            QuestionMsg::Dismiss(id) => self.close_questions(&thread_id, Some(&id)),
            QuestionMsg::AutoAdvance(..) => {}
        }
        // Those that are over are gone, and others may be on show already.
        if let Some(on_show) = self.questions.get_mut(&thread_id).filter(|q| q.id == state.id) {
            *on_show = state;
        }
        then
    }
}
