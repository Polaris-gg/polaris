//! The message being written.

use super::*;

/// Native multi-file dialog.
pub(super) async fn pick_files() -> Vec<PathBuf> {
    polaris_core::platform::pick(Pick::Files, "Attach files", &[]).await
}

impl App {
    /// What goes into the message: words, files, pictures and quotes.
    /// The message box is in sight and nothing lies over it. When a thread opens or the window comes
    /// to the front it takes the keys then (`focusComposer`), unless the terminal under it has them.
    pub(super) fn awaits_words(&self) -> bool {
        self.page == Page::Chat && self.active_lead().is_some_and(|lead| !self.drawer_open(lead)) && !self.keys_taken()
    }

    pub(super) fn composing_msg(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::TypeAhead(txt) => {
                // The palette comes into sight a moment late (see `Frost`): what is typed until
                // then is meant for it.
                if let Some(p) = &self.palette {
                    let more = p.typed(&txt);
                    return Task::batch([self.palette_update(more), iced::widget::operation::focus(crate::palette::INPUT_ID)]);
                }
                // With the right panel's list of surfaces in sight, a surface's letter opens it.
                if let Some(s) = self.launcher_surface(&txt) {
                    return self.panel_update(crate::panel::PanelMsg::Open(s));
                }
                if txt == "/" && matches!(self.page, Page::Settings(_)) && !self.modal_open() {
                    return iced::widget::operation::focus(crate::settings_view::SEARCH_ID);
                }
                // On the page of the usage a letter goes to each of its views.
                if let Some(tab) = crate::pages::UsageTab::of(&txt).filter(|_| self.page == Page::Usage && !self.covered()) {
                    return self.update_inner(Msg::UsageTab(tab));
                }
                // With an agent's question in sight, a digit picks that option of it.
                if let Some(pick) = self.question_digit(&txt) {
                    return self.question_update(pick);
                }
                let open = self.page == Page::Chat
                    && self.active_thread.is_some()
                    && !self.popup_held()
                    && !self.modal_open()
                    && self.menu.is_none();
                if open {
                    use text_editor::{Action, Edit, Motion};
                    // Keep the draft and add to its end, as if the caret had been there.
                    self.editor.perform(Action::Move(Motion::DocumentEnd));
                    for c in txt.chars() {
                        self.editor.perform(Action::Edit(Edit::Insert(c)));
                    }
                    return iced::widget::operation::focus(COMPOSER_ID);
                }
            }
            Msg::Editor(action) => {
                // As long as nothing is written, a digit picks an option of the question in sight.
                if let text_editor::Action::Edit(text_editor::Edit::Insert(c)) = &action
                    && self.editor.is_empty()
                    && let Some(pick) = self.question_digit(&c.to_string())
                {
                    return self.question_update(pick);
                }
                self.editor.perform(action);
            }
            Msg::Recall(direction) => {
                use polaris_core::recall::{self, Direction};
                use text_editor::{Action, Motion};
                // The key moves the caret wherever it can: only from the first line going back,
                // and from the last going forward, is it the history's (`isCaretOnVisualEdge`).
                let before = self.editor.cursor();
                self.editor.perform(Action::Move(if direction == Direction::Back { Motion::Up } else { Motion::Down }));
                if self.editor.cursor() != before {
                    return Task::none();
                }
                let Some(thread) = self.active_thread.as_deref().and_then(|id| self.thread(id)) else { return Task::none() };
                let entries = recall::entries(&thread.messages);
                if let Some((position, prompt)) = recall::step(direction, &entries, self.recall.as_ref(), &self.editor.text()) {
                    self.editor = text_editor::Content::with_text(&prompt);
                    self.editor.perform(Action::Move(Motion::DocumentEnd));
                    self.recall = position;
                    // A recalled prompt opens no list (`setComposerTrigger(null)`): a word at its
                    // end that would open one stays shut, as if Escape had put the list away.
                    self.mention_shut = self.mention_word().map(|(line, word)| (word.kind, line, word.start));
                    self.mention = None;
                }
            }
            Msg::PickAttachments => {
                if !polaris_core::platform::has_dialog() {
                    self.say(Tone::Error, "No file dialog found", "Install xdg-desktop-portal, zenity or kdialog, or drop files onto the window.");
                    return Task::none();
                }
                return Task::perform(pick_files(), Msg::AttachPaths);
            }
            Msg::DropHover(on) => self.drop_hover = on,
            Msg::NewLine => {
                use crate::composer_lists::{NewLine, on_new_line};
                use text_editor::{Action, Edit, Motion};
                let line_no = self.editor.cursor().position.line;
                let line = self.editor.line(line_no).map(|l| l.text.into_owned()).unwrap_or_default();
                match on_new_line(&line) {
                    NewLine::Plain => self.editor.perform(Action::Edit(Edit::Enter)),
                    NewLine::Continue(prefix) => {
                        self.editor.perform(Action::Edit(Edit::Enter));
                        self.editor.perform(Action::Edit(Edit::Paste(std::sync::Arc::new(prefix))));
                    }
                    NewLine::EndList => {
                        self.editor.perform(Action::Move(Motion::End));
                        self.editor.perform(Action::Select(Motion::Home));
                        self.editor.perform(Action::Edit(Edit::Backspace));
                    }
                }
            }
            Msg::Paste => {
                return Task::perform(
                    async { polaris_core::attachment::from_clipboard().await.map_err(|e| format!("{e:#}")) },
                    Msg::Pasted,
                );
            }
            Msg::Pasted(Ok(polaris_core::attachment::Pasted::Nothing)) => return iced::clipboard::read().map(Msg::PasteText),
            Msg::Pasted(Ok(polaris_core::attachment::Pasted::Text(s))) => return self.update_inner(Msg::PasteText(Some(s))),
            Msg::Pasted(Ok(polaris_core::attachment::Pasted::Files(found))) => self.attachments.extend(found),
            Msg::Pasted(Err(e)) => self.failed("Could not attach what was pasted", e),
            Msg::PasteText(text) => {
                if let Some(s) = text.filter(|s| !s.is_empty()) {
                    self.editor.perform(text_editor::Action::Edit(text_editor::Edit::Paste(std::sync::Arc::new(s))));
                }
            }
            Msg::AttachPaths(paths) => {
                self.drop_hover = false;
                if paths.is_empty() || self.active_thread.is_none() || self.page != Page::Chat {
                    return Task::none();
                }
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            paths.iter().map(|p| polaris_core::attachment::import(p).map_err(|e| format!("{e:#}"))).collect()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Msg::Attached,
                );
            }
            Msg::Attached(results) => {
                for r in results {
                    match r {
                        Ok(a) => self.attachments.push(a),
                        Err(e) => self.failed("Could not attach a file", e),
                    }
                }
            }
            Msg::Reply(id, at) => {
                if self.active_thread.as_deref() == Some(id.as_str())
                    && let Some(Message::Assistant { text, .. }) = self.thread(&id).and_then(|t| t.messages.get(at))
                {
                    let reply = text.clone();
                    self.quote_reply(&reply);
                    // Quoted now or there already: what is typed next answers it.
                    return iced::widget::operation::focus(COMPOSER_ID);
                }
            }
            Msg::DropQuote(i) => {
                if i < self.quotes.len() {
                    self.quotes.remove(i);
                }
            }
            Msg::Selected(selected) => {
                self.cite = None;
                // Only a reply can be cited, and only when all that is selected is part of one.
                if let Some((s, source)) = selected.filter(|s| !s.text.trim().is_empty()).and_then(|s| s.source.map(|source| (s, source))).filter(|(_, source)| source & crate::said::PROMPT == 0) {
                    self.cite_n += 1;
                    let n = self.cite_n;
                    self.cite = Some(CiteAt { text: s.text, source, at: s.at, n, shown: false });
                    // `SELECTION_MULTI_CLICK_INTERVAL_MS`
                    return Task::perform(tokio::time::sleep(std::time::Duration::from_millis(500)), move |_| Msg::CiteReady(n));
                }
            }
            Msg::CiteReady(n) => {
                if let Some(cite) = self.cite.as_mut().filter(|c| c.n == n) {
                    cite.shown = true;
                }
            }
            Msg::Cite => return self.cite_selection(),
            Msg::RemoveAttachment(i) if i < self.attachments.len() => {
                self.attachments.remove(i);
            }
            _ => {}
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::provider::{Ask, AskKind, Choice, Question};

    #[test]
    fn a_thread_in_sight_takes_the_keys() {
        crate::alone::run("app::composing::tests::the_keys");
    }

    #[ignore = "a_thread_in_sight_takes_the_keys runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn the_keys() {
        let Some(dir) = crate::alone::folder() else { return };
        let (mut app, _) = App::new();
        assert!(!app.awaits_words(), "there is nothing to write to yet");
        let project = app.store.add_project(&dir).unwrap();
        drop(app.update(Msg::NewThread(project)));
        assert!(app.awaits_words());
        crate::alone::keys(&mut app, &format!("{}+K", crate::keys::COMMAND), false);
        assert!(app.palette.is_some() && !app.awaits_words(), "the palette is what is typed in");
        drop(app.update(Msg::Escape));
        assert!(app.awaits_words());
        drop(app.update(Msg::GoSection(Section::General)));
        assert!(!app.awaits_words());
        let id = app.active_thread.clone().unwrap();
        drop(app.update(Msg::SelectThread(id.clone())));
        assert!(app.awaits_words());

        // An agent asks. With the caret in the empty box a digit picks; once something is written it
        // is a part of that.
        drop(app.start_turn(id.clone(), "Paint it".into(), vec![]));
        let option = |label: &str| Choice { label: label.into(), ..Default::default() };
        let asked = Question { question: "Which color?".into(), options: vec![option("Red"), option("Blue")], multi: true, ..Default::default() };
        let ask = Ask { id: "q".into(), kind: AskKind::Questions, questions: vec![asked], ..Default::default() };
        let turn = (1..99).find(|turn| app.turns.current(&id, *turn)).unwrap();
        drop(app.update(Msg::Agent(id.clone(), turn, polaris_core::provider::AgentEvent::Ask(ask))));
        let press = |app: &mut App, c: char| drop(app.update(Msg::Editor(text_editor::Action::Edit(text_editor::Edit::Insert(c)))));
        let now = |app: &App| (app.question_of(&id).unwrap().1.draft.picked(0).to_vec(), app.editor.text().trim_end().to_owned());
        press(&mut app, '2');
        assert_eq!(now(&app), (vec!["Blue".to_owned()], String::new()));
        press(&mut app, '7');
        assert_eq!(now(&app).1, "7", "there is no seventh option");
        press(&mut app, '1');
        assert_eq!(now(&app).1, "71");
    }
}
