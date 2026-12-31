//! The way through pages and threads: back and forth, where each was left, and its draft.

use super::*;

/// A composer's text as a stored draft: nothing when it is only blank lines.
/// (`text_editor` always ends its text with a line break.)
pub(super) fn draft_of(text: &str) -> String {
    if text.trim().is_empty() { String::new() } else { text.strip_suffix('\n').unwrap_or(text).to_owned() }
}

/// Words to go on with: the caret stands after them.
pub(crate) fn to_go_on(words: &str) -> text_editor::Content {
    let mut content = text_editor::Content::with_text(words);
    content.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
    content
}

impl App {
    /// The arrangement as it is now, in the form the state file keeps.
    pub(super) fn layout(&self) -> Layout {
        use crate::pages::{ImportTab, UsageTab};
        use crate::panel::Surface;
        // A path that is no text would keep all of the state from being written.
        let mut open_dirs: Vec<PathBuf> = self.panel.open_dirs.iter().filter(|dir| dir.to_str().is_some()).cloned().collect();
        open_dirs.sort();
        let files = self.files.saved();
        let key = |s: &Surface| match s {
            Surface::Subagent | Surface::Terminal(_) | Surface::Browser(_) => None,
            Surface::File(id) => files.iter().position(|(file, _)| file == id).map(|at| format!("file:{at}")),
            _ => Some(s.key().to_owned()),
        };
        Layout {
            window: (self.window.width > 0.0 && self.window.height > 0.0).then_some((self.window.width, self.window.height)),
            panel_tabs: self.panel.tabs.iter().filter_map(key).collect(),
            panel_tab: self.panel.active.as_ref().and_then(key).unwrap_or_default(),
            panel_stack: if self.panel.stacked() { self.panel.shown().iter().filter_map(key).collect() } else { vec![] },
            panel_files: files.iter().map(|(_, file)| file.clone()).collect(),
            panel_width: self.panel.width,
            drawer_height: self.terms.height,
            open_dirs,
            show_settled: self.show_settled,
            show_snoozed: self.show_snoozed,
            sidebar_closed: self.sidebar_closed,
            hide_working: self.hide_working,
            usage_tab: match self.usage_tab {
                UsageTab::Cost => "cost",
                UsageTab::Tokens => "tokens",
                UsageTab::Limits => "limits",
            }
            .into(),
            usage_days: self.usage_days,
            import_tab: match self.import_tab {
                ImportTab::Sessions => "sessions",
                ImportTab::Apps => "apps",
            }
            .into(),
            tool: crate::view::tool_of(self.last_tool).1.to_owned(),
            split: self.split_saved(),
            board: (!self.bench.board.is_first()).then(|| self.bench.board.clone()),
        }
    }

    /// Notes a changed arrangement; it is written with the next save.
    pub(super) fn keep_layout(&mut self) {
        let now = self.layout();
        if now != self.store.state.layout {
            self.store.state.layout = now;
            self.save_soon = true;
        }
    }

    /// A thread on screen has been seen: what its agents finished is no news anymore.
    pub(super) fn mark_read(&mut self, thread_id: &str) {
        let lead = self.store.state.lead_of(thread_id).to_owned();
        self.catch_up(&lead);
        for th in self.store.state.threads.iter_mut().filter(|th| th.unread && (th.id == lead || th.lead.as_deref() == Some(lead.as_str()))) {
            th.unread = false;
            self.save_soon = true;
        }
    }

    /// Adds the page on screen to the history, unless it is the place noted last.
    pub(super) fn note_place(&mut self) {
        let thread = if self.page == Page::Chat { self.active_lead() } else { self.doc_in_sight() };
        if self.nav.current().is_some_and(|(page, id)| *page == self.page && id.as_deref() == thread) {
            return;
        }
        let place = (self.page, thread.map(str::to_owned));
        self.nav.visit(place);
    }

    /// Whether a place can still be opened (its thread or document may have been deleted since).
    pub(super) fn place_lives(&self, (page, id): &(Page, Option<String>)) -> bool {
        id.as_deref().is_none_or(|id| if *page == Page::Workspace { self.store.state.docs.iter().any(|doc| doc.id == id) } else { self.thread(id).is_some() })
    }

    /// One step through the places opened before (or after) this one, past threads deleted since.
    pub(super) fn step(&mut self, forward: bool) -> Task<Msg> {
        let hops = if forward { self.nav.ahead().position(|p| self.place_lives(p)) } else { self.nav.behind().position(|p| self.place_lives(p)) };
        let Some(hops) = hops else { return Task::none() };
        let mut place = None;
        for _ in 0..=hops {
            place = if forward { self.nav.forward() } else { self.nav.back() };
        }
        place.map_or(Task::none(), |p| self.open_place(p))
    }

    /// Shows a place of the history.
    pub(super) fn open_place(&mut self, (page, thread): (Page, Option<String>)) -> Task<Msg> {
        let go = match (page, thread) {
            (Page::Chat, Some(id)) => Msg::SelectThread(id),
            (Page::Chat, None) => {
                (self.page, self.active_thread) = (Page::Chat, None);
                return Task::none();
            }
            (Page::Dashboard, _) => Msg::GoHome,
            (Page::Workspace, Some(id)) => Msg::OpenDoc(id),
            (Page::Workspace, None) => Msg::GoWorkspace,
            (Page::Skills, _) => Msg::GoSkills,
            (Page::Usage, _) => Msg::GoUsage,
            (Page::Import, _) => Msg::GoImport,
            (Page::PullRequests, _) => Msg::GoPulls,
            (Page::Combined, _) => Msg::Combined(CombinedMsg::Open(self.combined.project.clone())),
            (Page::Settings(section), _) => Msg::GoSection(section),
        };
        self.update_inner(go)
    }

    /// Each thread keeps its own unsent text, attachments and quotes: leaving a thread stores them with it,
    /// opening one brings its own back. A message that both switched threads and filled the
    /// composer (a pull request review, a fresh chat) keeps what it filled in.
    pub(super) fn swap_draft(&mut self, before: Option<String>, text_before: String) {
        let text_now = self.editor.text();
        let went = std::mem::take(&mut self.typed_went);
        if self.active_thread == before {
            if text_now != text_before
                && let Some(t) = before.as_deref().and_then(|id| self.store.thread_mut(id))
            {
                t.draft = draft_of(&text_now);
                self.save_soon = true;
            }
            return;
        }
        let left = if went { String::new() } else { text_before };
        let filled = text_now != left;
        if let Some(old) = before {
            if let Some(t) = self.store.thread_mut(&old) {
                t.draft = draft_of(&left);
            }
            let held = std::mem::take(&mut self.attachments);
            if !held.is_empty() {
                self.attachments_of.insert(old.clone(), held);
            }
            let quoted = std::mem::take(&mut self.quotes);
            if !quoted.is_empty() {
                self.quotes_of.insert(old, quoted);
            }
        }
        if let Some(new) = self.active_thread.clone() {
            self.attachments = self.attachments_of.remove(&new).unwrap_or_default();
            self.quotes = self.quotes_of.remove(&new).unwrap_or_default();
            if !filled {
                let draft = self.thread(&new).map(|t| t.draft.clone()).unwrap_or_default();
                match self.beside.as_mut().and_then(|beside| beside.words_if(&draft)) {
                    // The one that had the focus shows its own in return.
                    Some(words) => std::mem::swap(&mut self.editor, words),
                    None => self.editor = to_go_on(&draft),
                }
            } else if let Some(t) = self.store.thread_mut(&new) {
                t.draft = draft_of(&text_now);
            }
        }
        self.save_soon = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_is_gone_on_with_at_its_end() {
        let mut composer = to_go_on("Sketch the tide\ntable");
        composer.perform(text_editor::Action::Edit(text_editor::Edit::Insert('s')));
        assert_eq!(draft_of(&composer.text()), "Sketch the tide\ntables");
    }

    #[test]
    fn drafts_drop_blank_text() {
        assert_eq!(draft_of("  \n\n"), "");
        assert_eq!(draft_of("hello\nworld\n"), "hello\nworld");
    }
}
