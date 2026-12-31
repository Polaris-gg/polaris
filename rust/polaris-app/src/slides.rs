//! Panels that slide in and out: the sidebar, the right panel and the terminals under a chat
//! (`panelAnimations.ts`). What is beside them takes its new size at once and only the panel moves,
//! so a long chat is laid out one time and a shell is told its size once.

use crate::app::{App, Msg, Page};
use crate::theme::Tokens;
use crate::view::El;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer};
use iced::widget::container;
use iced::{Event, Length, Rectangle, Renderer, Size, Theme, Vector, window};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Sidebar,
    Right,
    Drawer,
}

/// The way of a panel: 0 is its place, 1 is out of sight.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Way {
    since: Instant,
    secs: f32,
    from: f32,
    to: f32,
}

impl Way {
    fn away(&self, now: Instant) -> f32 {
        let share = now.saturating_duration_since(self.since).as_secs_f32() / self.secs;
        self.from + (self.to - self.from) * crate::anim::ease_out(share)
    }

    fn goes_on(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.since).as_secs_f32() < self.secs
    }
}

/// How each panel moves, or moved last.
#[derive(Default)]
pub struct Slides([Option<Way>; 3]);

/// How far a panel is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Out {
    Shut,
    Beside,
    /// Over the whole main area.
    Whole,
}

impl App {
    /// Panels slide: the user asked for it, and nothing says that things should keep still.
    pub(crate) fn slides(&self) -> bool {
        self.settings().panel_motion > 0 && !self.calm() && !crate::plus::less_motion()
    }

    pub(crate) fn panels_out(&self) -> [Out; 3] {
        let out = |open| if open { Out::Beside } else { Out::Shut };
        let right = if self.page == Page::Chat && self.docked() && self.panel.maximized { Out::Whole } else { out(self.page == Page::Chat && self.docked()) };
        [out(!self.sidebar_hidden()), right, out(self.active_lead().is_some_and(|lead| self.drawer_open(lead)))]
    }

    /// After every message: panels it opened or shut begin to move. If it led somewhere else
    /// (`gone`), everything is in its place there at once.
    pub(crate) fn slides_sync(&mut self, before: [Out; 3], gone: bool) {
        if gone || !self.slides() {
            self.sliding = Slides::default();
            return;
        }
        let (now, secs, after) = (Instant::now(), self.settings().panel_motion as f32 / 1000.0, self.panels_out());
        for (way, (before, after)) in self.sliding.0.iter_mut().zip(before.into_iter().zip(after)) {
            let to = match (before, after) {
                (a, b) if a == b => continue,
                (Out::Shut, Out::Beside) => 0.0,
                (Out::Beside, Out::Shut) => 1.0,
                _ => {
                    *way = None;
                    continue;
                }
            };
            // One that turns round goes on from where it is.
            *way = Some(Way { since: now, secs, from: way.map_or(1.0 - to, |w| w.away(now)), to });
        }
    }

    pub(crate) fn moves(&self, panel: Side) -> bool {
        self.sliding.0[panel as usize].is_some_and(|w| w.goes_on(Instant::now()))
    }

    /// An open panel, where it is at this moment. `this`: it is the one that moves, not another of
    /// its kind.
    pub(crate) fn coming<'a>(&self, panel: Side, this: bool, content: impl Into<El<'a>>) -> El<'a> {
        let way = self.sliding.0[panel as usize].filter(|w| this && w.to < 1.0);
        El::new(Slider { content: content.into(), panel, way, leaves: false })
    }

    /// A panel that is shut and still on its way out, over what has its room already. Behind glass
    /// or before a picture both would show through each other: there it is gone at once.
    pub(crate) fn leaving(&self, panel: Side) -> bool {
        self.moves(panel) && self.glass().is_none() && self.backdrop().is_none() && self.sliding.0[panel as usize].is_some_and(|w| w.to > 0.0)
    }

    pub(crate) fn going<'a>(&self, t: Tokens, panel: Side, content: impl Into<El<'a>>) -> El<'a> {
        let ground = if panel == Side::Sidebar { t.sidebar } else { t.background };
        let content = container(content).style(move |_| crate::view::surface(ground, iced::Color::TRANSPARENT, 0.0));
        El::new(Slider { content: content.into(), panel, way: self.sliding.0[panel as usize], leaves: true })
    }
}

struct Slider<'a> {
    content: El<'a>,
    panel: Side,
    way: Option<Way>,
    /// It is only looked at any more.
    leaves: bool,
}

impl Widget<Msg, Theme, Renderer> for Slider<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::stateless()
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }
    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, op: &mut dyn Operation) {
        if !self.leaves {
            self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, op);
        }
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        viewport: &Rectangle,
    ) {
        if !self.leaves {
            self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
        }
        if matches!(event, Event::Window(window::Event::RedrawRequested(_))) && self.way.is_some_and(|w| w.goes_on(Instant::now())) {
            shell.request_redraw();
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &Renderer) -> mouse::Interaction {
        if self.leaves { mouse::Interaction::None } else { self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer) }
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Msg, Theme, Renderer>> {
        if self.leaves { None } else { self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation) }
    }
    fn draw(&self, tree: &Tree, renderer: &mut Renderer, theme: &Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let away = self.way.map_or(0.0, |w| w.away(Instant::now()));
        let bounds = layout.bounds();
        let by = match self.panel {
            _ if away <= 0.0 => return self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport),
            // Not even the last bit of it is there.
            _ if away >= 1.0 => return,
            Side::Sidebar => Vector::new(-bounds.width * away, 0.0),
            Side::Right => Vector::new(bounds.width * away, 0.0),
            Side::Drawer => Vector::new(0.0, bounds.height * away),
        };
        renderer.with_layer(bounds, |renderer| {
            renderer.with_translation(by, |renderer| self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, mouse::Cursor::Unavailable, viewport));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Flag;
    use polaris_core::model::ProviderKind;
    use std::time::Duration;

    #[test]
    fn the_way_of_a_panel() {
        let since = Instant::now();
        let after = |ms| since + Duration::from_millis(ms);
        let shuts = Way { since, secs: 0.2, from: 0.0, to: 1.0 };
        assert_eq!((shuts.away(since), shuts.away(after(200)), shuts.away(after(900))), (0.0, 1.0, 1.0));
        assert!(shuts.goes_on(after(199)) && !shuts.goes_on(after(200)));
        // Opened again on its way it comes back from there.
        let turned = Way { since: after(100), secs: 0.2, from: shuts.away(after(100)), to: 0.0 };
        assert_eq!(turned.away(after(100)), shuts.away(after(100)));
        assert_eq!(turned.away(after(300)), 0.0);
    }

    #[test]
    fn panels_move() {
        crate::alone::run("slides::tests::moving");
    }

    /// In a process of its own, as it is the whole app.
    #[test]
    #[ignore = "run by the one above"]
    fn moving() {
        let Some(dir) = crate::alone::folder() else { return };
        let (mut app, _) = App::new();
        let moves = |app: &App| app.sliding.0.map(|w| w.map(|w| w.to));
        app.page = Page::Dashboard;
        let _ = app.update(Msg::ToggleSidebar);
        assert_eq!(moves(&app), [None; 3], "off at first");
        assert!(app.sidebar_hidden() && !app.leaving(Side::Sidebar));

        app.store.state.settings.panel_motion = 400;
        let _ = app.update(Msg::ToggleSidebar);
        assert_eq!(moves(&app), [Some(0.0), None, None]);
        let _ = app.update(Msg::ToggleSidebar);
        assert_eq!(moves(&app), [Some(1.0), None, None]);
        assert!(app.sidebar_hidden() && app.leaving(Side::Sidebar), "it is seen going");
        assert!(app.sliding.0[0].is_some_and(|w| w.from < 1.0), "from where it was");
        drop(app.view());
        // Behind glass one would see through it.
        app.store.state.settings.transparent = true;
        assert!(!app.leaving(Side::Sidebar));
        app.store.state.settings.transparent = false;
        // The other two, at a thread.
        let project = app.store.add_project(&dir).unwrap();
        let thread = app.store.add_thread(&project, ProviderKind::Codex).unwrap();
        let _ = app.update(Msg::SelectThread(thread));
        assert_eq!(moves(&app), [None; 3], "a page has everything in its place");
        app.store.state.settings.show_right_panel = false;
        for to in [0.0, 1.0] {
            let _ = app.update(Msg::Toggle(Flag::RightPanel));
            assert_eq!(moves(&app), [None, Some(to), None]);
            assert_eq!(app.leaving(Side::Right), to == 1.0);
            drop(app.view());
        }
        // Another page has it, too.
        let _ = app.update(Msg::GoSection(crate::app::Section::Appearance));
        assert_eq!(moves(&app), [None; 3]);
        // The same goes for Calm mode.
        app.store.state.settings.calm = true;
        let _ = app.update(Msg::ToggleSidebar);
        assert_eq!(moves(&app), [None; 3]);
    }
}
