//! What waits in a composer to be sent. A new thread in which nothing was sent yet is no thread to
//! the lists: with something in its composer it is a draft, a row of its own on top of the sidebar
//! once it was left (`SidebarDraftBlock` in the Electron app's `Sidebar.tsx`), and "New thread"
//! takes up an empty one again. A thread with a draft for its next message has a pen in its row.

use crate::app::*;
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::thread_menu::{MenuMsg, MenuPage};
use crate::ui::{self, Position};
use crate::uifont;
use crate::view::*;
use iced::widget::{button, column, container, mouse_area, row, space, text_editor};
use iced::{Alignment, Color, Length, Shadow};
use polaris_core::attachment::Attachment;
use polaris_core::context::{self, Quote};
use polaris_core::model::{NEW_THREAD, Thread, WorktreeRef, now_secs};

/// What waited in a composer and was thrown away.
#[derive(Clone, Debug)]
pub struct Thrown {
    /// Nothing was sent in it: it went, too.
    thread: Option<Box<Thread>>,
    words: String,
    files: Vec<Attachment>,
    quotes: Vec<Quote>,
}

/// What a row says of a draft: the first line that was typed, else how much there is to send.
fn preview(words: &str, things: usize) -> Option<String> {
    let typed = context::headline(words).lines().map(str::trim).find(|line| !line.is_empty()).map(str::to_owned);
    typed.or_else(|| (things > 0).then(|| format!("{things} attachment{}", if things == 1 { "" } else { "s" })))
}

/// The pen that marks what was not sent.
fn pen<'a>(t: Tokens) -> El<'a> {
    icon("square-pen", t.s(12.0), t.warning_text).into()
}

/// The paper of a row with a draft (`bg-warning/4`), and what the pointer adds to it.
pub(crate) fn paper(t: Tokens) -> (Color, Color) {
    (ui::fade(t.warning, 0.04), ui::fade(t.warning, 0.05))
}

impl App {
    /// Nothing was sent in this thread, and nothing else makes it more than a page to write on.
    pub(crate) fn unsent(&self, th: &Thread) -> bool {
        // A worktree made for it alone would be out of sight with it.
        let own_tree = |w: &WorktreeRef| !self.store.state.threads.iter().any(|other| other.id != th.id && other.worktree.as_ref().is_some_and(|o| o.path == w.path));
        th.messages.is_empty()
            && th.title == NEW_THREAD
            && th.lead.is_none()
            && th.session_id.is_none()
            && th.seed.is_none()
            && th.queued.is_empty()
            && !self.store.state.is_pinned(&th.id)
            && !self.running.contains_key(&th.id)
            && !self.scripts.holds(&th.id)
            && self.waits_for(&th.id).is_none()
            && !th.worktree.as_ref().is_some_and(own_tree)
            && self.store.state.crew(&th.id).len() == 1
    }

    /// The agent of a thread whose composer holds something that was not sent.
    fn begun(&self, lead: &str) -> Option<&Thread> {
        self.store.state.crew(lead).into_iter().find(|agent| self.draft_says(agent).is_some())
    }

    /// What waits in the composer of a thread, in a few words.
    pub(crate) fn draft_says(&self, th: &Thread) -> Option<String> {
        let here = self.active_thread.as_deref() == Some(th.id.as_str());
        let many = |here_are: usize, kept: Option<usize>| if here { here_are } else { kept.unwrap_or(0) };
        let files = many(self.attachments.len(), self.attachments_of.get(&th.id).map(Vec::len));
        let quotes = many(self.quotes.len(), self.quotes_of.get(&th.id).map(Vec::len));
        preview(&th.draft, files + quotes)
    }

    /// The new threads that hold something, the newest first, and what their rows say. One that is
    /// open says what it did when it was opened: its row does not change with every letter, and
    /// there is none before it was left once.
    pub(crate) fn drafts(&self) -> Vec<(&Thread, String)> {
        let open = |th: &Thread| self.sight().contains(&th.id);
        let opened = |th: &Thread| self.opened_drafts.iter().find(|(id, _)| *id == th.id).and_then(|(_, says)| says.clone());
        let says = |th: &Thread| if open(th) { opened(th) } else { self.draft_says(th) };
        let unsent = self.store.state.threads.iter().filter(|th| self.listed(th) && self.unsent(th));
        let mut all: Vec<(&Thread, String)> = unsent.filter_map(|th| Some((th, says(th)?))).collect();
        all.sort_by_key(|(th, _)| std::cmp::Reverse(th.updated_at));
        all
    }

    /// Notes what the threads that came on screen hold. Runs after every message.
    pub(crate) fn drafts_opened(&mut self, before: &[String]) {
        let sight = self.sight();
        self.opened_drafts.retain(|(id, _)| sight.contains(id));
        for id in sight.into_iter().filter(|id| !before.contains(id)) {
            let says = self.thread(&id).and_then(|th| self.draft_says(th));
            self.opened_drafts.push((id, says));
        }
    }

    /// A new thread for a project (`tree`: in this worktree), or the one that is still empty.
    pub(crate) fn fresh_thread(&mut self, project_id: &str, tree: Option<&WorktreeRef>) -> anyhow::Result<String> {
        let provider = self.provider;
        let place = |th: &Thread| th.worktree.as_ref().map(|w| w.path.clone());
        let same = |th: &&Thread| th.project_id == project_id && place(th) == tree.map(|w| w.path.clone());
        let beside = |th: &Thread| self.beside_lead() == Some(th.id.as_str());
        let empty = self.store.state.threads.iter().filter(same).find(|th| self.unsent(th) && !beside(th) && self.draft_says(th).is_none()).map(|th| th.id.clone());
        let (id, new) = match empty {
            Some(id) => (id, false),
            None => (self.store.add_thread(project_id, provider)?, true),
        };
        if let Some(th) = self.store.thread_mut(&id) {
            // What was picked in it stays picked. One in which nothing was goes on like a new one.
            if new || th.model.is_none() && th.effort.is_none() {
                th.provider = provider;
            }
            (th.worktree, th.updated_at) = (tree.cloned(), now_secs());
        }
        self.persist();
        Ok(id)
    }

    /// The empty ones that were left behind go when Polaris starts.
    pub(crate) fn drop_empty_threads(&mut self) {
        let open = [self.active_thread.as_deref(), self.beside_lead()];
        let gone: Vec<String> = self.store.state.threads.iter().filter(|th| !open.contains(&Some(th.id.as_str())) && self.unsent(th) && self.draft_says(th).is_none()).map(|th| th.id.clone()).collect();
        if !gone.is_empty() {
            self.store.state.threads.retain(|th| !gone.contains(&th.id));
            self.save_soon = true;
        }
    }

    /// Throws away what waits in a thread's composer, and the thread with it if nothing was ever
    /// sent in it.
    pub(crate) fn throw_draft(&mut self, id: &str) -> Option<Thrown> {
        let whole = self.thread(id).map(|th| self.unsent(th))?;
        let open = self.active_thread.as_deref() == Some(id);
        let files = if open { std::mem::take(&mut self.attachments) } else { self.attachments_of.remove(id).unwrap_or_default() };
        let quotes = if open { std::mem::take(&mut self.quotes) } else { self.quotes_of.remove(id).unwrap_or_default() };
        let thread = whole.then(|| self.thread(id).cloned().map(Box::new)).flatten();
        let words = std::mem::take(&mut self.store.thread_mut(id)?.draft);
        if open {
            self.editor = text_editor::Content::new();
        }
        if whole {
            let r = self.store.delete_thread(id);
            self.report(r);
        } else {
            self.persist();
        }
        Some(Thrown { thread, words, files, quotes })
    }

    /// Whether what was thrown away can still come back: nothing else is in its composer now.
    pub(crate) fn takes_draft(&self, id: &str, thrown: &Thrown) -> bool {
        match self.thread(id) {
            Some(th) => thrown.thread.is_none() && self.draft_says(th).is_none(),
            None => thrown.thread.as_ref().is_some_and(|th| self.project(&th.project_id).is_some()),
        }
    }

    pub(crate) fn bring_draft(&mut self, id: &str, thrown: Thrown) {
        let Thrown { thread, words, files, quotes } = thrown;
        self.store.state.threads.extend(thread.map(|th| *th));
        // The one the composer stands for, also while another page is on screen.
        if self.active_thread.as_deref() == Some(id) {
            self.editor = text_editor::Content::with_text(&words);
            (self.attachments, self.quotes) = (files, quotes);
        } else {
            if !files.is_empty() {
                self.attachments_of.insert(id.to_owned(), files);
            }
            if !quotes.is_empty() {
                self.quotes_of.insert(id.to_owned(), quotes);
            }
        }
        if let Some(th) = self.store.thread_mut(id) {
            th.draft = words;
        }
    }

    /// The pen in the row of a thread whose next message was begun, and what throws that away. The
    /// thread that is open shows it itself.
    pub(crate) fn draft_mark<'a>(&self, t: Tokens, lead: &Thread) -> Option<(El<'a>, El<'a>)> {
        let agent = self.begun(&lead.id).filter(|_| !self.in_sight(&lead.id))?;
        Some((ui::tip(t, pen(t), "Unsent draft", None, Position::Top), discard(t, &agent.id, 14.0)))
    }

    /// The row of a new thread that was not sent, as high as that of a thread.
    pub(crate) fn draft_row<'a>(&'a self, t: Tokens, th: &'a Thread, says: String) -> El<'a> {
        let pname = self.project(&th.project_id).map_or("?", |p| p.name.as_str());
        let active = self.page == Page::Chat && self.active_thread.as_deref() == Some(th.id.as_str());
        let discard = (self.hover_thread.as_deref() == Some(th.id.as_str())).then(|| discard(t, &th.id, 12.0));
        let head = row![
            pen(t),
            project_bot(t, pname, t.s(16.0), crate::bot::Mood::Idle, false),
            fit(pname, t.s(12.0)).font(uifont::medium()).color(t.meta).width(Length::Fill),
        ];
        let head = head.push(discard).spacing(6).height(t.s(20.0)).align_y(Alignment::Center);
        let title = fit(says, t.s(14.0)).line(t.s(20.0)).font(uifont::medium()).color(ui::fade(t.foreground, 0.9));
        let body = container(column![head, space().height(t.s(4.0)), title]).height(t.s(60.0));
        let face = button(body).on_press(Msg::SelectThread(th.id.clone())).width(Length::Fill).padding([8, 10]).style(|_, _| button::Style::default());
        let (rest, over) = paper(t);
        let card = crate::anim::hover(face, over, 8.0).base(if active { Color::TRANSPARENT } else { rest }, None, Shadow::default()).selected(active, t.row_active, None);
        let card = mouse_area(card)
            .on_enter(Msg::Hover(th.id.clone()))
            .on_exit(Msg::Unhover(th.id.clone()))
            .on_right_press(Msg::ThreadMenu(MenuMsg::Open(th.id.clone(), MenuPage::Main)));
        container(card).padding([2, 0]).into()
    }
}

/// The ✕ that throws a draft away.
fn discard<'a>(t: Tokens, id: &str, size: f32) -> El<'a> {
    crate::sidebar::act(t, "", "x", size, "Discard draft", Msg::ThreadMenu(MenuMsg::Discard(id.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;
}
