//! The window: moving, sizing and closing it.

use super::*;

impl App {
    /// The window itself, and its end.
    pub(super) fn window_msg(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::DragWindow => return iced::window::latest().and_then(iced::window::drag),
            Msg::Minimize => return iced::window::latest().and_then(|id| iced::window::minimize(id, true)),
            Msg::ToggleMaximize => return iced::window::latest().and_then(iced::window::toggle_maximize),
            // What is not saved can be saved first.
            Msg::CloseWindow if self.studio.holds_the_window() => {
                crate::leave::stays();
                return self.update_inner(Msg::GoSkills);
            }
            // What was typed into an open file goes there first.
            Msg::CloseWindow if let Some(name) = self.files.hold() => {
                crate::leave::stays();
                self.say(Tone::Warn, format!("{name} is not saved"), "Something else changed it while you were writing, or it cannot be written to. Close Polaris again to leave it as it is.");
            }
            Msg::CloseWindow => {
                // The draft typed last is saved on the way out.
                if let Some(t) = self.active_thread.clone().and_then(|id| self.store.thread_mut(&id)) {
                    t.draft = draft_of(&self.editor.text());
                }
                self.persist();
                // The process may take a moment longer than the window.
                polaris_core::instance::release();
                self.closing = true;
                crate::leave::for_certain(LEAVE_LIMIT);
                self.link.stop();
                // Turns that run end here. An agent that is told when a turn is stopped (OpenCode
                // goes on, the next time its service starts, with a turn that just died) is told
                // now, and the window waits out of sight until it has left.
                let resting = self.resting.drain().map(|(_, rest)| rest.handle);
                for turn in self.running.drain().map(|(_, turn)| turn).chain(resting) {
                    turn.abort();
                }
                // So does what sets a worktree up.
                self.scripts.stop();
                // So does an agent that writes the description of a pull request.
                if let Some(np) = &mut self.new_pull {
                    np.writing = None;
                }
                let hide = iced::window::latest().and_then(|id| iced::window::set_mode(id, iced::window::Mode::Hidden));
                // A press on a notification would open nothing any more.
                let told = self.outside.clear();
                let leave = async move {
                    let _ = tokio::join!(polaris_core::provider::left(LEAVE_LIMIT), tokio::time::timeout(std::time::Duration::from_secs(1), told));
                };
                let leave = Task::perform(leave, |()| Msg::Closed);
                return Task::batch([hide, leave]);
            }
            Msg::Closed => {
                crate::leave::for_certain(std::time::Duration::ZERO);
                return iced::window::latest().and_then(iced::window::close);
            }
            Msg::ResizeEdge(dir) => return iced::window::latest().and_then(move |id| iced::window::drag_resize(id, dir)),
            Msg::CursorMoved(p) => {
                self.cursor = p;
                if self.panel.dragging {
                    return self.panel_update(crate::panel::PanelMsg::DragTo(p.x));
                }
                if self.terms.held() {
                    return self.term_update(TermMsg::Drag(p.y));
                }
            }
            Msg::WindowResized(size) => {
                self.window = size;
                if crate::frame::FRAMED {
                    return crate::frame::ask();
                }
            }
            Msg::FullScreen(full) => self.full_screen = full,
            Msg::WindowFocus(focused) => {
                self.focused = focused;
                self.leads = Default::default();
                // Who comes back has seen what was told outside, and may have changed files elsewhere.
                if focused {
                    drop(self.outside.clear());
                    self.diffs.stale = true;
                    self.combined.stale_all();
                    self.files.stale();
                    // What is typed in keeps the keys. Without them the message box has them, or a
                    // first letter could open one of the right panel's tabs instead.
                    if self.awaits_words() {
                        use iced::advanced::widget::{operate, operation::focusable::count};
                        return operate(count()).then(|fields| if fields.focused.is_none() { iced::widget::operation::focus(COMPOSER_ID) } else { Task::none() });
                    }
                }
            }
            _ => {}
        }
        Task::none()
    }
}
