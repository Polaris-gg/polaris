//! Keys and the pointer: what a shortcut stands for, and what the window listens to.

use super::*;

/// What a key means wherever focus is: a shortcut, Escape, the palette's and the tuner's keys.
/// One of the two listeners of the window (`App::subscription`); the screenshot puppet calls
/// both for the keys of its script, so a scripted key goes the way a real one does.
pub(crate) fn hear_keys(ev: event::Event, status: event::Status, _window: iced::window::Id) -> Option<Msg> {
    match ev {
        // A terminal with the focus owns all keys but a few.
        event::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, text, repeat, .. }) if crate::term_view::focused().is_some() => {
            let own = || crate::term_keys::own(&key, modifiers).map(|own| Msg::Term(TermMsg::Key(own)));
            crate::keys::everywhere(&key, modifiers, text.as_deref()).map(Msg::Shortcut).or_else(own).filter(|_| !repeat)
        }
        // So does a web page.
        event::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, text, repeat, .. }) if crate::page_view::focused().is_some() => {
            let own = || crate::page_keys::own(&key, modifiers).map(|own| Msg::Web(WebMsg::Key(own)));
            crate::keys::everywhere(&key, modifiers, text.as_deref()).map(Msg::Shortcut).or_else(own).filter(|_| !repeat)
        }
        // In a document that is written Ctrl+B is bold, not the sidebar.
        event::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, physical_key, modifiers, text, .. }) if crate::doc_view::takes(&key, physical_key, modifiers, text.as_deref()) => None,
        event::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, text, repeat, .. }) => {
            use iced::keyboard::key::Named;
            // Held down it is one shortcut: a sentence put in twenty times, or a panel that opens
            // and closes as often, is nobody's wish.
            if let Some(keys) = crate::keys::combo(&key, modifiers, text.as_deref()) {
                return (!repeat).then_some(Msg::Combo(keys, status == event::Status::Ignored));
            }
            let iced::keyboard::Key::Named(named) = key else { return None };
            match named {
                Named::Enter if modifiers.is_empty() => (status == event::Status::Ignored && !repeat).then_some(Msg::Confirm),
                Named::Escape => Some(Msg::Escape),
                Named::ArrowDown => Some(Msg::Palette(crate::palette::PaletteMsg::Move(1))),
                Named::ArrowUp => Some(Msg::Palette(crate::palette::PaletteMsg::Move(-1))),
                Named::ArrowRight => Some(Msg::TuneStep(1)),
                Named::ArrowLeft => Some(Msg::TuneStep(-1)),
                Named::Home => Some(Msg::TuneEnd(false)),
                Named::End => Some(Msg::TuneEnd(true)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The other listener: the pointer, the keys no field took, and files dropped on the window.
pub(crate) fn hear_rest(ev: event::Event, status: event::Status, _window: iced::window::Id) -> Option<Msg> {
    match ev {
        event::Event::Mouse(mouse::Event::CursorMoved { position }) => Some(Msg::CursorMoved(position)),
        // Letting go ends a drag of the right panel's edge, wherever the pointer is.
        event::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => Some(Msg::Panel(crate::panel::PanelMsg::Drag(false))),
        // The thumb buttons of a mouse. Over a web page they are for that.
        event::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back | mouse::Button::Forward)) if crate::page_view::pointed() => None,
        event::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back)) => Some(Msg::NavBack),
        event::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Forward)) => Some(Msg::NavForward),
        // Printable keys no focused widget used: they belong in the composer.
        event::Event::Keyboard(iced::keyboard::Event::KeyPressed { text: Some(txt), modifiers, .. })
            if status == event::Status::Ignored
                && !modifiers.control()
                && !modifiers.alt()
                && !modifiers.logo()
                && txt.chars().all(|c| !c.is_control()) =>
        {
            Some(Msg::TypeAhead(txt.to_string()))
        }
        event::Event::Window(iced::window::Event::Focused) => Some(Msg::WindowFocus(true)),
        event::Event::Window(iced::window::Event::Unfocused) => {
            crate::keys::hold(iced::keyboard::Modifiers::empty());
            Some(Msg::WindowFocus(false))
        }
        event::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(held)) => crate::keys::hold(held).map(Msg::Leads),
        event::Event::Window(iced::window::Event::FileDropped(path)) => Some(Msg::AttachPaths(vec![path])),
        event::Event::Window(iced::window::Event::FileHovered(_)) => Some(Msg::DropHover(true)),
        event::Event::Window(iced::window::Event::FilesHoveredLeft) => Some(Msg::DropHover(false)),
        _ => None,
    }
}

impl App {
    /// What a keyboard shortcut does with what is in view; nothing where it does not apply.
    pub(super) fn shortcut(&self, action: crate::keys::Action) -> Option<Msg> {
        use crate::keys::Action as A;
        let chat = self.page == Page::Chat;
        let thread = self.active_thread.clone().filter(|_| chat);
        let project = self.active_project_id();
        let popup = |kind: PopupKind| chat.then(|| if self.popup.as_ref().is_some_and(|p| p.kind == kind) { Msg::ClosePopup } else { Msg::OpenPopup(kind) });
        match action {
            A::Sidebar => Some(Msg::ToggleSidebar),
            A::Back => Some(Msg::NavBack),
            A::Forward => Some(Msg::NavForward),
            A::ThreadAbove => self.thread_beside(-1).filter(|_| !self.covered()).map(Msg::StepTo),
            A::ThreadBelow => self.thread_beside(1).filter(|_| !self.covered()).map(Msg::StepTo),
            A::ReviewNext => Some(Msg::ReviewNext),
            A::Palette => Some(Msg::Palette(crate::palette::PaletteMsg::Toggle)),
            A::GoToFile => Some(Msg::Palette(crate::palette::PaletteMsg::Find(crate::palette::View::Files))),
            A::FindText => Some(Msg::Palette(crate::palette::PaletteMsg::Find(crate::palette::View::Text))),
            A::Usage => Some(Msg::GoUsage),
            A::OtherSide => self.beside_lead().map(|_| Msg::Split(crate::split::SplitMsg::Other)),
            A::NewThread => Some(self.new_thread_msg(false)),
            A::NewThreadHere => Some(self.new_thread_msg(true)),
            A::NewComputerThread => Some(Msg::NewComputerThread),
            A::OpenIn => project.map(|id| Msg::OpenIn(crate::open_in::OpenInMsg::Favorite(id))),
            A::Terminal => thread.map(|_| Msg::Term(TermMsg::Flip)),
            A::Browser => thread.map(|_| Msg::Web(WebMsg::Flip)),
            A::RightPanel => chat.then_some(Msg::Toggle(Flag::RightPanel)),
            // Closes the tab in view, as in the Electron app; with none open the key is left alone.
            A::CloseRightPanel => self.panel.active.filter(|_| chat && self.settings().show_right_panel).map(|s| Msg::Panel(crate::panel::PanelMsg::Close(s))),
            A::Diff => thread.map(|_| Msg::Diff(crate::diff_tab::DiffMsg::Flip)),
            A::ModelPicker => popup(PopupKind::Model),
            A::Effort => popup(PopupKind::Tune),
            A::Access => popup(PopupKind::Access),
            // The two under a new thread's composer (`context_strip`).
            A::Checkout | A::Branch => {
                let project = self.thread(thread.as_deref()?).filter(|t| t.messages.is_empty()).and_then(|t| self.project(&t.project_id)).filter(|p| !p.computer)?;
                let branch = action == A::Branch;
                popup(if branch { PopupKind::Branch } else { PopupKind::Checkout }).filter(|_| !branch || self.git.get(&project.id).is_some_and(|git| git.branch.is_some()))
            }
            A::Pin => {
                let lead = self.thread(self.store.state.lead_of(thread.as_deref()?)).filter(|t| self.listed(t) && !self.unsent(t))?;
                Some(Msg::ThreadMenu(crate::thread_menu::MenuMsg::Pin(lead.id.clone(), !self.store.state.is_pinned(&lead.id))))
            }
            A::CopyPull => self.pull_in_sight().map(Msg::CopyPull),
            A::Appearance => Some(Msg::NextScheme),
            A::Themes => Some(Msg::Palette(crate::palette::PaletteMsg::List(crate::palette::View::Themes))),
            A::CopyThread => self.reference(self.thread(thread.as_deref()?)?).map(|(_, words, said)| Msg::CopySaying(words, said)),
            A::SendAway => thread.filter(|_| !self.covered()).map(|_| Msg::SendAway),
            // Only the open picker hears these: elsewhere they are the text field's.
            A::RailUp | A::RailDown => self.popup.as_ref().filter(|p| p.kind == PopupKind::Model).map(|_| Msg::SetRail(self.rail_beside(if action == A::RailUp { -1 } else { 1 }))),
            A::Settle => {
                let lead = self.store.state.lead_of(thread.as_deref()?).to_owned();
                let settled = self.thread(&lead).is_some_and(|t| self.place(t, now_secs()) == polaris_core::settle::Place::Settled);
                Some(Msg::Settle(lead, !settled))
            }
            A::Stash => chat.then_some(Msg::Stash(crate::stash::StashMsg::Key)),
            A::SteerQueued => self.thread(thread.as_deref()?).filter(|t| !self.covered() && self.steers_next(t)).map(|_| Msg::Queue(QueueMsg::Steer(0))),
            A::EditQueued => self.thread(thread.as_deref()?).filter(|t| self.edits_last(t)).map(|t| Msg::Queue(QueueMsg::Edit(t.queued.len() - 1))),
            // Models while they are listed, else threads.
            A::Nth(n) if self.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Model) => self.nth_model(n).map(|id| Msg::PickModel(id.to_owned())),
            A::Nth(n) => self.thread_rows().get(n).filter(|_| !self.covered()).map(|th| Msg::StepTo(th.id.clone())),
        }
    }

    /// The thread's first queued message can be sent now, as a steer of its turn.
    pub fn steers_next(&self, thread: &Thread) -> bool {
        self.running.contains_key(&thread.id) && !thread.queued.is_empty() && !self.queue_edit.as_ref().is_some_and(|e| e.thread_id == thread.id && e.index == 0)
    }

    /// The thread's last queued message can be taken into the composer.
    pub fn edits_last(&self, thread: &Thread) -> bool {
        !thread.queued.is_empty() && self.queue_edit.is_none()
    }

    pub(super) fn subscription(&self) -> Subscription<Msg> {
        Subscription::batch([
            // Shortcuts and the palette's keys work wherever focus is.
            event::listen_with(hear_keys),
            event::listen_with(hear_rest),
            iced::time::every(std::time::Duration::from_secs(5)).map(|_| Msg::Tick),
            self.notes.beats(),
            self.voice_line(),
            // Only while a reply is being written.
            if self.streams.any() { iced::time::every(crate::streamed::LOOK).map(|_| Msg::Streaming) } else { Subscription::none() },
            if self.settings().snapshots {
                iced::time::every(std::time::Duration::from_secs(1)).map(|_| Msg::Snap(crate::snapshots::SnapMsg::Poll))
            } else {
                Subscription::none()
            },
            // The clock of a worktree that is being set up, and of a commit, push or pull.
            if self.scripts.at_work() || self.ship.at_work() { iced::time::every(std::time::Duration::from_secs(1)).map(|_| Msg::Nothing) } else { Subscription::none() },
            iced::window::resize_events().map(|(_, size)| Msg::WindowResized(size)),
            // Alt+F4, the taskbar, ⌘Q, the session ending: the same way out as the window's own
            // button.
            iced::window::close_requests().map(|_| Msg::CloseWindow),
            iced::system::theme_changes().map(Msg::SystemTheme),
        ])
    }
}
