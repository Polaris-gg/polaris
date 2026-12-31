//! What lies over the page, and what Escape closes first.

use super::*;

/// What can be open over the window and closed with Escape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layer {
    /// Somebody talks into the composer: Escape throws it away.
    Voice,
    /// A thread on its way from the sidebar to one side of the chat.
    Drag,
    /// Settings is listening for a shortcut: Escape is its "never mind".
    KeywordListen,
    Palette,
    /// A picture shown large.
    Viewer,
    Fresh,
    ModelMenu,
    Popup,
    /// "Edit from here?"
    Rewind,
    /// "Choose thread icon"
    Icon,
    /// "Close terminal?"
    TermClose,
    /// "Connect Roblox Studio".
    Roblox,
    /// The dialog of a project's action is listening for its shortcut.
    ScriptListen,
    /// The dialog that adds or edits a project's action.
    Script,
    PlanSave,
    /// Commit, push or merge: a question before it.
    Ship,
    NewPull,
    Add,
    PlanMenu,
    Filter,
    /// The menu of a file.
    FileMenu,
    LinkMenu,
    /// That of a terminal.
    TermMenu,
    /// The list of a web page's field.
    PageList,
    ThreadMenu,
    ProjectMenu,
    /// The menu of a keyword's chip.
    KeywordMenu,
    /// The field for a comment on a quote.
    Comment,
    /// The list of stashed prompts over the composer.
    Stash,
    /// What a web page asks, while the keys are its own.
    PageAsk,
    /// Parts of a web page are pointed at.
    PageMarks,
    /// The field in the place of a thread's title.
    Naming,
    /// Threads of the sidebar are picked: Escape lets go of them.
    Picked,
    /// The menu of a document, or a question about it.
    Doc,
    /// The dialog for a new skill, or a question about those that were not saved.
    Skill,
    /// The dashboard is arranged, or a link added to it.
    Arrange,
    /// Under everything: the keyword strip's own field.
    KeywordField,
}

/// The topmost of the layers that are open, in the order `view.rs` stacks them: the one Escape
/// closes.
pub(super) fn topmost(open: impl Fn(Layer) -> bool) -> Option<Layer> {
    use Layer::*;
    [Voice, Drag, KeywordListen, ScriptListen, Palette, Viewer, Fresh, ModelMenu, Popup, Script, Roblox, TermClose, Rewind, Icon, PlanSave, Ship, NewPull, Add, PlanMenu, Filter, PageList, TermMenu, FileMenu, LinkMenu, ThreadMenu, ProjectMenu, KeywordMenu, Skill, Doc, Comment, Stash, PageAsk, PageMarks, Naming, Picked, Arrange, KeywordField].into_iter().find(|layer| open(*layer))
}

impl App {
    /// Whether a pop-up takes the keys: not one that is there only while the pointer rests on
    /// what opened it.
    pub fn popup_held(&self) -> bool {
        self.popup.as_ref().is_some_and(|p| !p.hover)
    }

    /// A dialog (new chat, add project, new pull request, palette, saving a plan, going back to
    /// before a prompt) is open.
    pub fn modal_open(&self) -> bool {
        self.fresh_open || self.add.is_some() || self.new_pull.is_some() || self.palette.is_some() || self.plan_save.is_some() || self.rewind.is_some() || self.choosing.is_some() || self.terms.asked.is_some() || self.roblox.is_some() || self.scripts.editing.is_some() || self.ship.dialog.is_some() || self.workspace.asks() || self.studio.asks()
    }

    /// Whether a layer is open over the window.
    pub(super) fn layer_open(&self, layer: Layer) -> bool {
        match layer {
            Layer::Voice => self.talk.listens(),
            Layer::Drag => self.dragged.is_some() || self.sweep.is_some(),
            Layer::KeywordListen => self.keywords.listening.is_some() || self.keys.listening.is_some(),
            Layer::Palette => self.palette.is_some(),
            Layer::Viewer => self.viewer.is_some(),
            Layer::Fresh => self.fresh_open,
            Layer::ModelMenu => self.open_model_menu().is_some(),
            Layer::Popup => self.popup.is_some(),
            Layer::PlanSave => self.plan_save.is_some(),
            Layer::Rewind => self.rewind.is_some(),
            Layer::Icon => self.choosing.is_some(),
            Layer::TermClose => self.terms.asked.is_some(),
            Layer::Roblox => self.roblox.is_some(),
            Layer::ScriptListen => self.scripts.listening(),
            Layer::Script => self.scripts.editing.is_some(),
            Layer::Ship => self.ship.dialog.is_some(),
            Layer::NewPull => self.new_pull.is_some(),
            Layer::Add => self.add.is_some(),
            Layer::PlanMenu => self.plan_menu.is_some(),
            Layer::Filter => self.filter_open,
            // A thread's menu or that of a tab of the panel: a click beside one closes it, so never both.
            Layer::ThreadMenu => self.thread_menu.is_some() || self.panel.tab_menu.is_some(),
            Layer::FileMenu => self.file_menu.is_some(),
            Layer::LinkMenu => self.link_menu.is_some(),
            Layer::TermMenu => self.terms.menu_open(),
            Layer::PageList => self.web.listing().is_some(),
            Layer::ProjectMenu => self.menu.is_some(),
            Layer::KeywordMenu => self.keywords.menu.is_some(),
            Layer::Comment => self.comment.is_some(),
            Layer::Stash => self.stash_menu.is_some(),
            Layer::PageAsk => self.web.asks_for_keys(),
            Layer::PageMarks => self.web.marking().is_some(),
            Layer::Naming => self.names.changing(),
            Layer::Picked => self.chosen.any(),
            Layer::Doc => self.workspace.covered(),
            Layer::Skill => self.studio.asks(),
            Layer::Arrange => self.page == Page::Dashboard && self.bench.busy(),
            Layer::KeywordField => self.keywords.adding.is_some() && self.settings().keywords_on && self.page == Page::Chat,
        }
    }

    /// Whether a dialog or a menu is over the page (the fields of the keyword strip and of a
    /// thread's title, and what a web page asks, are part of the page).
    pub fn covered(&self) -> bool {
        topmost(|layer| !matches!(layer, Layer::KeywordField | Layer::Naming | Layer::Picked | Layer::Arrange | Layer::PageAsk | Layer::PageMarks) && self.layer_open(layer)).is_some()
    }

    /// The same of what takes the keys: a pop-up does not that only comes with the pointer.
    pub(crate) fn keys_taken(&self) -> bool {
        let takes = |layer| match layer {
            Layer::KeywordField | Layer::Naming | Layer::Picked | Layer::Arrange | Layer::PageMarks => false,
            Layer::Popup => self.popup_held(),
            layer => self.layer_open(layer),
        };
        topmost(takes).is_some()
    }

    /// What Escape does: closes the topmost thing open over the window with that thing's own
    /// message, so it goes exactly as its close button would. A dialog that is at work stays.
    pub(super) fn escape(&self) -> Option<Msg> {
        let open = |layer| self.layer_open(layer);
        Some(match topmost(open)? {
            Layer::Voice => Msg::Voice(crate::voice::VoiceMsg::Drop),
            Layer::Drag => Msg::Split(crate::split::SplitMsg::Cancel),
            Layer::KeywordListen if self.keys.listening.is_some() => Msg::Keys(crate::keys_view::KeysMsg::Listen(None)),
            Layer::KeywordListen => Msg::Keyword(crate::keywords::KeywordMsg::Listen(None)),
            Layer::Palette => Msg::Palette(crate::palette::PaletteMsg::Escape),
            Layer::Viewer => Msg::Viewer(crate::viewer::ViewerMsg::Close),
            Layer::Fresh => Msg::FreshClose,
            Layer::ModelMenu => Msg::CloseModelMenu,
            Layer::Popup => Msg::ClosePopup,
            Layer::PlanSave if self.plan_save.as_ref().is_some_and(|s| s.busy) => return None,
            Layer::PlanSave => Msg::Plan(PlanMsg::SaveClose),
            Layer::Rewind if self.rewind.as_ref().is_some_and(|r| r.busy) => return None,
            Layer::Rewind => Msg::Rewind(crate::rewind::RewindMsg::Close),
            Layer::Icon => Msg::Icon(crate::own_icons::IconMsg::Close),
            Layer::TermClose => Msg::Term(TermMsg::Answer(false)),
            Layer::Roblox => Msg::Roblox(crate::roblox_view::RobloxMsg::Close),
            Layer::ScriptListen => Msg::Script(crate::scripts::ScriptMsg::Listen(false)),
            Layer::Script => Msg::Script(crate::scripts::ScriptMsg::Close),
            Layer::PlanMenu => Msg::Plan(PlanMsg::CloseMenu),
            Layer::NewPull if self.new_pull.as_ref().is_some_and(|np| np.busy) => return None,
            Layer::NewPull => Msg::NewPull(crate::new_pull::NewPullMsg::Close),
            Layer::Ship => Msg::Ship(crate::shipping::ShipMsg::Close),
            Layer::Add => Msg::CloseAdd,
            Layer::Filter => Msg::FilterMenu(false),
            Layer::ThreadMenu if self.panel.tab_menu.is_some() => Msg::Panel(crate::panel::PanelMsg::CloseTabMenu),
            Layer::ThreadMenu => Msg::ThreadMenu(MenuMsg::Close),
            Layer::FileMenu => Msg::File(crate::file_menu::FileMsg::Close),
            Layer::LinkMenu => Msg::WebLink(crate::web_links::WebLinkMsg::Close),
            Layer::TermMenu => Msg::Term(TermMsg::CloseMenu),
            Layer::PageList => Msg::Web(WebMsg::Choose(None)),
            Layer::PageAsk => Msg::Web(WebMsg::Answer(self.web.asking()?, false)),
            Layer::PageMarks => Msg::Web(WebMsg::Do(self.web.marking()?.id, crate::browser_tab::Deed::Mark)),
            Layer::ProjectMenu => Msg::CloseMenu,
            Layer::KeywordMenu => Msg::Keyword(crate::keywords::KeywordMsg::CloseMenu),
            Layer::Comment => Msg::Quote(crate::citations::QuoteMsg::Cancel),
            Layer::Stash => Msg::Stash(crate::stash::StashMsg::Close),
            Layer::Naming => Msg::Name(crate::naming::NameMsg::Drop),
            Layer::Picked => Msg::ThreadMenu(crate::thread_menu::MenuMsg::Unpick),
            Layer::Doc => Msg::Doc(crate::workspace::DocMsg::Close),
            Layer::Skill => Msg::Skill(crate::skills_view::SkillMsg::Close),
            Layer::Arrange => Msg::Board(crate::dashboard::BoardMsg::Escape),
            Layer::KeywordField => Msg::Keyword(crate::keywords::KeywordMsg::Adding(None)),
        })
    }

    /// A dialog is hidden for the frame the window is captured in, so its field can take the
    /// keys only now that it is in sight.
    pub(super) fn dialog_focus(&self) -> Task<Msg> {
        if self.palette.is_some() {
            return iced::widget::operation::focus(crate::palette::INPUT_ID);
        }
        if self.plan_save.is_some() {
            return iced::widget::operation::focus(PLAN_PATH_ID).chain(iced::widget::operation::move_cursor_to_end(PLAN_PATH_ID));
        }
        if self.scripts.editing.is_some() {
            return crate::scripts::focus_name();
        }
        if self.choosing.is_some() {
            return crate::own_icons::focus_search();
        }
        if let Some(field) = self.workspace.field() {
            return iced::widget::operation::focus(field.clone()).chain(iced::widget::operation::select_all(field));
        }
        if let Some(field) = self.studio.field() {
            return iced::widget::operation::focus(field.clone()).chain(iced::widget::operation::move_cursor_to_end(field));
        }
        if matches!(self.ship.dialog, Some(crate::shipping::Dialog::Commit(_))) {
            return iced::widget::operation::focus(crate::shipping::MESSAGE);
        }
        if matches!(self.ship.dialog, Some(crate::shipping::Dialog::Publish(_))) {
            return crate::shipping::focus_repository();
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_closes_what_is_on_top() {
        assert_eq!(topmost(|_| false), None, "nothing open: Escape is nobody's");
        assert_eq!(topmost(|l| l == Layer::ProjectMenu), Some(Layer::ProjectMenu));
        // The field of the keyword strip is part of the page: Escape closes it last of all.
        assert_eq!(topmost(|l| matches!(l, Layer::KeywordField | Layer::KeywordMenu)), Some(Layer::KeywordMenu));
        assert_eq!(topmost(|l| matches!(l, Layer::KeywordField | Layer::ThreadMenu)), Some(Layer::ThreadMenu));
        // A model's menu is over the picker it was opened from.
        assert_eq!(topmost(|l| matches!(l, Layer::Popup | Layer::ModelMenu)), Some(Layer::ModelMenu));
        // A pop-up opened from a dialog goes before the dialog, and the palette before everything.
        assert_eq!(topmost(|l| matches!(l, Layer::Popup | Layer::NewPull | Layer::ThreadMenu)), Some(Layer::Popup));
        assert_eq!(topmost(|l| matches!(l, Layer::Add | Layer::Filter)), Some(Layer::Add));
        // A plan's menu is under the dialogs, and the dialog that saves a plan over them.
        assert_eq!(topmost(|l| matches!(l, Layer::PlanMenu | Layer::ThreadMenu)), Some(Layer::PlanMenu));
        assert_eq!(topmost(|l| matches!(l, Layer::PlanSave | Layer::Add | Layer::PlanMenu)), Some(Layer::PlanSave));
        // Escape throws away what somebody is saying, wherever the keyboard is; a thread on its way
        // beside another one is let go of before anything else.
        assert_eq!(topmost(|_| true), Some(Layer::Voice));
        // While Settings listens for a shortcut, Escape ends that next.
        let open = |but: &'static [Layer]| topmost(move |l| l != Layer::Voice && !but.contains(&l));
        assert_eq!(open(&[]), Some(Layer::Drag));
        assert_eq!(open(&[Layer::Drag]), Some(Layer::KeywordListen));
        // So does the dialog of a project's action, which stays open after that.
        assert_eq!(open(&[Layer::Drag, Layer::KeywordListen]), Some(Layer::ScriptListen));
        assert_eq!(open(&[Layer::Drag, Layer::KeywordListen, Layer::ScriptListen]), Some(Layer::Palette));
        assert_eq!(topmost(|l| matches!(l, Layer::Script | Layer::ThreadMenu)), Some(Layer::Script));
        assert_eq!(topmost(|l| matches!(l, Layer::Viewer | Layer::Popup)), Some(Layer::Viewer));
        assert_eq!(topmost(|l| matches!(l, Layer::Stash | Layer::KeywordField)), Some(Layer::Stash));
        assert_eq!(topmost(|l| matches!(l, Layer::Comment | Layer::KeywordField)), Some(Layer::Comment));
        assert_eq!(topmost(|l| matches!(l, Layer::FileMenu | Layer::KeywordField)), Some(Layer::FileMenu));
        // So is the field in the place of a thread's title.
        assert_eq!(topmost(|l| matches!(l, Layer::Naming | Layer::ThreadMenu)), Some(Layer::ThreadMenu));
        assert_eq!(topmost(|l| l == Layer::Naming), Some(Layer::Naming));
        assert_eq!(topmost(|l| matches!(l, Layer::Picked | Layer::ThreadMenu)), Some(Layer::ThreadMenu));
        // What a web page asks is part of it: any menu goes first.
        assert_eq!(topmost(|l| matches!(l, Layer::PageAsk | Layer::ThreadMenu)), Some(Layer::ThreadMenu));
        assert_eq!(topmost(|l| matches!(l, Layer::PageAsk | Layer::PageList)), Some(Layer::PageList));
    }
}
