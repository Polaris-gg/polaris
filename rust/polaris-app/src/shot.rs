//! Developer hook for checking the look without a screen grabber: with
//! `POLARIS_SHOT=/tmp/x.rgba` the app captures its own window after
//! `POLARIS_SHOT_DELAY` ms (default 2500), writes `"<w> <h>\n"` plus raw RGBA
//! to that file and quits. Unset, it does nothing. The capture reuses the
//! last drawn frame, so a text editor changed since then can come out blank;
//! `grim` on the real window shows what is on screen.

use crate::app::Msg;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, overlay, renderer};
use iced::{Event, Length, Point, Rectangle, Size, Task, Vector, keyboard, mouse};
use std::time::{Duration, Instant};

/// A pause of `ms` milliseconds. The first of them starts the clock: they count from when the app's
/// tasks run, which without a window is after its first picture (`headless::run`).
async fn after(ms: u64) {
    trace();
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

pub fn boot() -> Option<Task<Msg>> {
    std::env::var_os("POLARIS_SHOT")?;
    let ms = std::env::var("POLARIS_SHOT_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(2500);
    // POLARIS_SHOT_POPUP=model|effort|access|usage|context|project|fresh|add|add-list|add-many|pull|pull-ai opens that pop-up or dialog first.
    let popup = match std::env::var("POLARIS_SHOT_POPUP").as_deref() {
        Ok("model") => Some(crate::app::PopupKind::Model),
        Ok("effort") => Some(crate::app::PopupKind::Tune),
        Ok("access") => Some(crate::app::PopupKind::Access),
        Ok("usage") => Some(crate::app::PopupKind::Usage),
        Ok("context") => Some(crate::app::PopupKind::Context),
        Ok("project") => Some(crate::app::PopupKind::DraftProject),
        Ok("tune") => Some(crate::app::PopupKind::Tune),
        _ => None,
    };
    let fresh = std::env::var("POLARIS_SHOT_POPUP").as_deref() == Ok("fresh");
    // add: the Add project dialog, creating a folder named "site".
    let add = std::env::var("POLARIS_SHOT_POPUP").as_deref() == Ok("add");
    let add_list = std::env::var("POLARIS_SHOT_POPUP").as_deref() == Ok("add-list");
    let add_many = std::env::var("POLARIS_SHOT_POPUP").as_deref() == Ok("add-many");
    let pull = std::env::var("POLARIS_SHOT_POPUP").as_deref() == Ok("pull");
    let pull_ai = std::env::var("POLARIS_SHOT_POPUP").as_deref() == Ok("pull-ai");
    let open = match popup {
        None if pull => Task::perform(after(600), |_| Msg::NewPull(crate::new_pull::NewPullMsg::Open(None))),
        // pull-ai: then Write with AI, once the folder is read.
        None if pull_ai => Task::batch([
            Task::perform(after(600), |_| Msg::NewPull(crate::new_pull::NewPullMsg::Open(None))),
            Task::perform(after(6000), |_| Msg::NewPull(crate::new_pull::NewPullMsg::Describe)),
        ]),
        None if add => Task::perform(after(600), |_| Msg::OpenAdd)
            .chain(Task::done(Msg::AddPick(Some(crate::add_project::AddSource::New))))
            .chain(Task::done(Msg::AddInput("site".into()))),
        // add-list: the ways to add one. add-many: several repositories, those of POLARIS_SHOT_REPOS;
        // with POLARIS_SHOT_CLONE they are cloned.
        None if add_list => Task::perform(after(600), |_| Msg::OpenAdd),
        None if add_many => {
            let repos = std::env::var("POLARIS_SHOT_REPOS").unwrap_or_default();
            let edit = iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(std::sync::Arc::new(repos)));
            let go = if std::env::var_os("POLARIS_SHOT_CLONE").is_some() { Task::done(Msg::AddSubmit) } else { Task::none() };
            Task::perform(after(600), |_| Msg::OpenAdd)
                .chain(Task::done(Msg::AddPick(Some(crate::add_project::AddSource::Many))))
                .chain(Task::done(Msg::Many(crate::add_project::ManyMsg::Edit(edit))))
                .chain(go)
        }
        None if fresh => Task::perform(after(600), |_| Msg::FreshOpen),
        Some(k) => Task::perform(after(600), move |_| Msg::OpenPopup(k)),
        None => Task::none(),
    };
    // POLARIS_SHOT_TYPE=<text> puts that text in the composer (`@s` opens the list of files);
    // POLARIS_SHOT_NUDGE=<n> then presses the down arrow n times, and POLARIS_SHOT_TAKE takes the lit row.
    let typed = match std::env::var("POLARIS_SHOT_TYPE") {
        Ok(words) if !words.is_empty() => Task::perform(after(900), move |_| Msg::PasteText(Some(words.clone()))),
        _ => Task::none(),
    };
    let nudges = std::env::var("POLARIS_SHOT_NUDGE").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let nudged = Task::batch((0..nudges).map(|i| Task::perform(after(2200 + 40 * i), |_| Msg::Mention(crate::mention::MentionMsg::Nudge(1)))));
    let taken = match std::env::var_os("POLARIS_SHOT_TAKE") {
        Some(_) => Task::perform(after(3200), |_| Msg::Mention(crate::mention::MentionMsg::Take(None))),
        None => Task::none(),
    };
    // POLARIS_SHOT_SEND=<ms> presses Enter that long after the start, which sends what
    // POLARIS_SHOT_TYPE wrote. POLARIS_SHOT_STEER=<text> is written while that turn runs and sent
    // at POLARIS_SHOT_STEER_AT=<ms>, which steers it; with POLARIS_SHOT_STEER_AS=queue it waits
    // behind the turn instead.
    let follow_up = match std::env::var("POLARIS_SHOT_STEER_AS").as_deref() {
        Ok("queue") => polaris_core::queue::Mode::Queue,
        _ => polaris_core::queue::Mode::Steer,
    };
    let at = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let sent = match at("POLARIS_SHOT_SEND") {
        Some(ms) => Task::perform(after(ms), |_| Msg::Send),
        None => Task::none(),
    };
    let steered = match (std::env::var("POLARIS_SHOT_STEER"), at("POLARIS_SHOT_STEER_AT")) {
        (Ok(words), Some(ms)) if !words.is_empty() => Task::batch([
            Task::perform(after(ms.saturating_sub(300)), move |_| Msg::PasteText(Some(words.clone()))),
            Task::perform(after(ms), move |_| Msg::SendAs(follow_up)),
        ]),
        _ => Task::none(),
    };
    // POLARIS_SHOT_PASTES=<ms>:<text>|<ms>:<text> puts each text in the composer at its time,
    // and sends nothing.
    let pastes = std::env::var("POLARIS_SHOT_PASTES").unwrap_or_default();
    let pasted = Task::batch(pastes.split('|').filter_map(|one| one.split_once(':')).filter_map(|(ms, words)| Some((ms.trim().parse::<u64>().ok()?, words.to_owned()))).map(|(ms, words)| {
        Task::perform(after(ms), move |_| Msg::PasteText(Some(words.clone())))
    }));
    // POLARIS_SHOT_ATTACH=<path>|<path> attaches these files to what is being written.
    let files: Vec<std::path::PathBuf> = std::env::var("POLARIS_SHOT_ATTACH").unwrap_or_default().split('|').filter(|p| !p.is_empty()).map(Into::into).collect();
    let attached = if files.is_empty() { Task::none() } else { Task::done(Msg::AttachPaths(files)) };
    Some(Task::batch([
        open,
        attached,
        typed,
        nudged,
        taken,
        sent,
        steered,
        pasted,
        Task::perform(after(ms), |_| ())
            .then(|_| iced::window::latest())
            .and_then(iced::window::screenshot)
            .map(Msg::Shot),
    ]))
}

pub fn save(s: iced::window::Screenshot) -> Task<Msg> {
    if let Some(path) = std::env::var_os("POLARIS_SHOT") {
        let mut out = format!("{} {}\n", s.size.width, s.size.height).into_bytes();
        out.extend_from_slice(&s.rgba);
        let _ = std::fs::write(path, out);
    }
    // The way out a person takes: a turn that still runs is told that it is over.
    Task::done(Msg::CloseWindow)
}

/// `POLARIS_SHOT_GLOW` forces the composer's beam for screenshots: a reasoning level
/// (`low`, `medium`, `high`, `xhigh`, `max`, `neutral`) as a running turn shows it, `typing-<level>`
/// for its preview while a message is written, `flash` for the low-usage warning or `idle`.
pub fn forced_glow() -> Option<crate::fx::Glow> {
    use crate::fx::{Glow, Tier, tier_for};
    let named = std::env::var("POLARIS_SHOT_GLOW").ok()?;
    let level = |name: &str| Some(tier_for(Some(name))).filter(|t| !matches!(t, Tier::None | Tier::Neutral) || name == "neutral");
    match named.as_str() {
        "flash" => Some(Glow::LowQuota),
        "idle" => Some(Glow::Idle),
        other => match other.strip_prefix("typing-") {
            Some(name) => level(name).map(Glow::Typing),
            None => level(other).map(Glow::Working),
        },
    }
}

/// `POLARIS_SHOT_SCALE=<factor>` draws the window as a screen of that scale would (1.25, 1.5, 2):
/// the picture comes out that much larger, which shows whether icons and pets stay sharp there.
pub fn scale() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("POLARIS_SHOT_SCALE").ok().and_then(|v| v.parse::<f32>().ok()).filter(|k| k.is_finite() && (0.5..=4.0).contains(k)).unwrap_or(1.0))
}

/// `POLARIS_SHOT_RUNNING=1` shows the composer as it is while a turn runs, so a screenshot can
/// show the Stop button, and the Steer button once something is typed.
pub fn forced_running() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("POLARIS_SHOT_RUNNING").is_some())
}

/// `POLARIS_SHOT_BEAM_AT=<seconds>` stops the beams' clock there, so a screenshot shows a chosen
/// moment of the animation.
pub fn beam_at() -> Option<f32> {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *AT.get_or_init(|| std::env::var("POLARIS_SHOT_BEAM_AT").ok().and_then(|v| v.parse().ok()))
}

// ------------------------------------------------------------------------ Puppet

type El<'a> = iced::Element<'a, Msg>;

/// The key of a scripted stroke.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pressed {
    Named(keyboard::key::Named),
    Char(char),
}

/// One thing the scripted pointer does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Wait(u64),
    Move(Point),
    Press(mouse::Button),
    Release(mouse::Button),
    /// So many clicks of the left button in one frame: frames may be too slow for two clicks to
    /// count as a double click.
    Taps(u8),
    /// Lines of the wheel; down is negative.
    Wheel(f32),
    /// A key goes down and up again while these modifiers are held.
    Key(Pressed, keyboard::Modifiers),
    /// These modifiers are held from here on, for a click with Shift.
    Hold(keyboard::Modifiers),
}

/// A stroke as a script writes it: `shift+tab`, `enter`, `ctrl+k`. The key is a name or one
/// character; `shift`, `ctrl`, `alt` and `cmd` are held with it.
fn stroke(words: &str) -> Option<(Pressed, keyboard::Modifiers)> {
    use keyboard::{Modifiers, key::Named};
    let mut held = Modifiers::empty();
    let mut key = None;
    for part in words.split('+') {
        let named = match part.to_ascii_lowercase().as_str() {
            "shift" => {
                held |= Modifiers::SHIFT;
                continue;
            }
            "ctrl" => {
                held |= Modifiers::CTRL;
                continue;
            }
            "alt" => {
                held |= Modifiers::ALT;
                continue;
            }
            "cmd" => {
                held |= Modifiers::LOGO;
                continue;
            }
            "tab" => Named::Tab,
            "enter" => Named::Enter,
            "escape" => Named::Escape,
            "backspace" => Named::Backspace,
            "delete" => Named::Delete,
            "space" => Named::Space,
            "up" => Named::ArrowUp,
            "down" => Named::ArrowDown,
            "left" => Named::ArrowLeft,
            "right" => Named::ArrowRight,
            "home" => Named::Home,
            "end" => Named::End,
            _ => {
                let mut letters = part.chars();
                match (letters.next(), letters.next()) {
                    (Some(one), None) => key = Some(Pressed::Char(one)),
                    _ => return None,
                }
                continue;
            }
        };
        key = Some(Pressed::Named(named));
    }
    key.map(|key| (key, held))
}

/// A stroke as the window tells of it: the modifiers go down, the key goes down and up, and the
/// modifiers are let go.
fn strokes(pressed: Pressed, held: keyboard::Modifiers) -> Vec<Event> {
    use keyboard::key::{Named, NativeCode, Physical};
    use keyboard::{Key, Location, Modifiers};
    let (key, modified_key, text) = match pressed {
        Pressed::Named(named) => {
            let text = match named {
                Named::Enter => Some("\r"),
                Named::Tab => Some("\t"),
                Named::Space => Some(" "),
                _ => None,
            };
            (Key::Named(named), Key::Named(named), text.map(Into::into))
        }
        Pressed::Char(c) => {
            let plain: String = c.to_lowercase().collect();
            let cased: String = if held.shift() { c.to_uppercase().collect() } else { plain.clone() };
            // With Ctrl or the logo key held, a letter is a shortcut and writes nothing. With
            // Alt alone it still writes its character, as Windows and Linux report it.
            let writes = !held.intersects(Modifiers::CTRL | Modifiers::LOGO);
            (Key::Character(plain.as_str().into()), Key::Character(cased.as_str().into()), writes.then(|| cased.as_str().into()))
        }
    };
    let physical_key = Physical::Unidentified(NativeCode::Unidentified);
    let location = Location::Standard;
    let down = keyboard::Event::KeyPressed { key: key.clone(), modified_key: modified_key.clone(), physical_key, location, modifiers: held, text, repeat: false };
    let up = keyboard::Event::KeyReleased { key, modified_key, physical_key, location, modifiers: held };
    let mut out = vec![Event::Keyboard(down), Event::Keyboard(up)];
    if !held.is_empty() {
        out.insert(0, Event::Keyboard(keyboard::Event::ModifiersChanged(held)));
        out.push(Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::empty())));
    }
    out
}

/// A pointer script as acts. Its steps are separated by spaces: `wait:<ms>`, `move:<x>,<y>`,
/// `click:<x>,<y>`, `double:<x>,<y>`, `triple:<x>,<y>`, `right:<x>,<y>`,
/// `drag:<x0>,<y0>,<x1>,<y1>` (`grab:` the same, not let go), `wheel:<x>,<y>,<lines>`,
/// `key:<stroke>` (see [`stroke`]) and
/// `hold:shift` or `hold:ctrl` until `hold:`. A step that does not read is left out.
fn acts(script: &str) -> Vec<Act> {
    use mouse::Button::{Left, Right};
    let mut out = Vec::new();
    for step in script.split_whitespace() {
        let (kind, rest) = step.split_once(':').unwrap_or((step, ""));
        let n: Vec<f32> = rest.split(',').filter_map(|v| v.parse().ok()).collect();
        let at = |i: usize| Point::new(n[i], n[i + 1]);
        match (kind, n.len()) {
            ("wait", 1) => out.push(Act::Wait(n[0] as u64)),
            ("move", 2) => out.push(Act::Move(at(0))),
            ("click", 2) => out.extend([Act::Move(at(0)), Act::Press(Left), Act::Release(Left)]),
            ("double", 2) => out.extend([Act::Move(at(0)), Act::Taps(2)]),
            ("triple", 2) => out.extend([Act::Move(at(0)), Act::Taps(3)]),
            ("right", 2) => out.extend([Act::Move(at(0)), Act::Press(Right), Act::Release(Right)]),
            // "grab" is a drag that is not let go: how things look meanwhile.
            ("drag" | "grab", 4) => {
                out.extend([Act::Move(at(0)), Act::Press(Left)]);
                out.extend((1..=8).map(|k| Act::Move(Point::new(n[0] + (n[2] - n[0]) * k as f32 / 8.0, n[1] + (n[3] - n[1]) * k as f32 / 8.0))));
                if kind == "drag" {
                    out.push(Act::Release(Left));
                }
            }
            ("wheel", 3) => out.extend([Act::Move(at(0)), Act::Wheel(n[2])]),
            ("hold", _) => out.push(Act::Hold(match rest {
                "shift" => keyboard::Modifiers::SHIFT,
                "ctrl" => keyboard::Modifiers::COMMAND,
                _ => keyboard::Modifiers::empty(),
            })),
            ("key", _) => out.extend(stroke(rest).map(|(key, held)| Act::Key(key, held))),
            _ => {}
        }
    }
    out
}

/// `POLARIS_SHOT_TRACE=1`: each act is told on stderr as it runs, with the time on the screenshot's
/// clock (see `after`). The script's own starts with the first frame that comes then.
fn trace() -> Option<Instant> {
    static BOOT: std::sync::OnceLock<Option<Instant>> = std::sync::OnceLock::new();
    *BOOT.get_or_init(|| std::env::var_os("POLARIS_SHOT_TRACE").map(|_| Instant::now()))
}

/// Where the script's pointer is, the act that comes next and when it may run.
#[derive(Default)]
struct PuppetState {
    at: Option<Point>,
    next: usize,
    due: Option<Instant>,
}

impl PuppetState {
    fn cursor(&self) -> mouse::Cursor {
        self.at.map_or(mouse::Cursor::Unavailable, mouse::Cursor::Available)
    }
}

struct Puppet<'a> {
    content: El<'a>,
    acts: &'static [Act],
}

/// `POLARIS_SHOT_ACTS=<script>` (see [`acts`]) moves a pointer of its own over the window and
/// clicks with it, one act a frame, in place of the real one: a screenshot can then show what a
/// click opened, a row under the pointer or what dragging selected. A ring marks where it is.
/// It reaches the widgets of the view, and the lists that iced lays over the window itself (a
/// drop-down's). A key it presses goes to the view as well: the widget with the focus hears it,
/// the app-wide shortcuts do not, since iced hands those out before the view is asked.
pub fn puppet<'a>(content: impl Into<El<'a>>) -> El<'a> {
    static ACTS: std::sync::OnceLock<Vec<Act>> = std::sync::OnceLock::new();
    let acts = ACTS.get_or_init(|| std::env::var("POLARIS_SHOT_ACTS").map(|s| acts(&s)).unwrap_or_default());
    if acts.is_empty() { content.into() } else { iced::Element::new(Puppet { content: content.into(), acts }) }
}

impl Widget<Msg, iced::Theme, iced::Renderer> for Puppet<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<PuppetState>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(PuppetState::default())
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
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, op: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, op);
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        viewport: &Rectangle,
    ) {
        // Only the script's pointer counts: the real one would make every run differ.
        if matches!(event, Event::Mouse(_) | Event::Touch(_)) {
            return;
        }
        let st = tree.state.downcast_mut::<PuppetState>();
        let mut acted: Vec<Event> = Vec::new();
        if let Event::Window(iced::window::Event::RedrawRequested(now)) = event
            && st.next < self.acts.len()
        {
            if st.due.is_none_or(|due| *now >= due) {
                let act = self.acts[st.next];
                if let Some(since) = trace() {
                    eprintln!("puppet: {} ms: act {} of {}: {act:?}", since.elapsed().as_millis(), st.next + 1, self.acts.len());
                }
                st.next += 1;
                st.due = Some(*now + Duration::from_millis(if let Act::Wait(ms) = act { ms } else { 0 }));
                let left = mouse::Button::Left;
                let pointer = |events: Vec<mouse::Event>| events.into_iter().map(Event::Mouse).collect();
                acted = match act {
                    Act::Wait(_) => vec![],
                    Act::Move(position) => {
                        st.at = Some(position);
                        // The app hears of the real pointer only: it is told where this one is,
                        // so that a menu opens where the script clicked.
                        shell.publish(Msg::CursorMoved(position));
                        pointer(vec![mouse::Event::CursorMoved { position }])
                    }
                    Act::Press(button) => pointer(vec![mouse::Event::ButtonPressed(button)]),
                    Act::Release(button) => pointer(vec![mouse::Event::ButtonReleased(button)]),
                    Act::Taps(n) => pointer((0..n).flat_map(|_| [mouse::Event::ButtonPressed(left), mouse::Event::ButtonReleased(left)]).collect()),
                    Act::Wheel(y) => pointer(vec![mouse::Event::WheelScrolled { delta: mouse::ScrollDelta::Lines { x: 0.0, y } }]),
                    Act::Key(key, held) => strokes(key, held),
                    Act::Hold(held) => vec![Event::Keyboard(keyboard::Event::ModifiersChanged(held))],
                };
            }
            match st.due.filter(|due| due > now) {
                Some(due) => shell.request_redraw_at(due),
                None => shell.request_redraw(),
            }
        }
        let cursor = st.cursor();
        let child = &mut tree.children[0];
        self.content.as_widget_mut().update(child, event, layout, cursor, renderer, clipboard, shell, viewport);
        for act in acted {
            // Each has a shell of its own, as the runtime gives one to each event: a click that
            // was taken does not keep the next from getting there.
            let mut said = Vec::new();
            let mut own = Shell::new(&mut said);
            // What lies over the window comes first, and hides the pointer from what is below it.
            let mut below = cursor;
            if let Some(mut list) = self.content.as_widget_mut().overlay(child, layout, renderer, viewport, Vector::ZERO) {
                let node = list.as_overlay_mut().layout(renderer, viewport.size());
                list.as_overlay_mut().update(&act, Layout::new(&node), cursor, renderer, clipboard, &mut own);
                if list.as_overlay().mouse_interaction(Layout::new(&node), cursor, renderer) != mouse::Interaction::None {
                    below = mouse::Cursor::Unavailable;
                }
            }
            if !own.is_event_captured() {
                self.content.as_widget_mut().update(child, &act, layout, below, renderer, clipboard, &mut own, viewport);
            }
            let status = own.event_status();
            shell.merge(own, std::convert::identity);
            // A key goes on to the window's own listeners, with what the widgets made of it, and so
            // does letting go of the mouse button.
            if !matches!(act, Event::Keyboard(_) | Event::Mouse(mouse::Event::ButtonReleased(_))) {
                continue;
            }
            let window = iced::window::Id::unique();
            for hear in [crate::app::hear_keys, crate::app::hear_rest] {
                if let Some(msg) = hear(act.clone(), status, window) {
                    shell.publish(msg);
                }
            }
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, _cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        let cursor = tree.state.downcast_ref::<PuppetState>().cursor();
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }
    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Msg, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, _cursor: mouse::Cursor, viewport: &Rectangle) {
        let st = tree.state.downcast_ref::<PuppetState>();
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, st.cursor(), viewport);
        if let Some(p) = st.at {
            let ring = renderer::Quad {
                bounds: Rectangle { x: p.x - 7.0, y: p.y - 7.0, width: 14.0, height: 14.0 },
                border: iced::Border { color: iced::Color::from_rgb(1.0, 0.25, 0.75), width: 1.5, radius: 7.0.into() },
                ..Default::default()
            };
            renderer.with_layer(*viewport, |r| r.fill_quad(ring, iced::Color::TRANSPARENT));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_script_reads_as_acts() {
        use mouse::Button::Left;
        assert_eq!(acts("wait:500 click:10,20 nonsense move:1"), [Act::Wait(500), Act::Move(Point::new(10.0, 20.0)), Act::Press(Left), Act::Release(Left)]);
        let drag = acts("drag:0,0,80,40");
        assert_eq!((drag.len(), drag[1], drag[10]), (11, Act::Press(Left), Act::Release(Left)));
        assert_eq!(drag[9], Act::Move(Point::new(80.0, 40.0)), "it ends where it was told to");
        assert_eq!(acts("double:5,6 triple:7,8"), [Act::Move(Point::new(5.0, 6.0)), Act::Taps(2), Act::Move(Point::new(7.0, 8.0)), Act::Taps(3)]);
    }

    #[test]
    fn a_script_presses_keys() {
        use keyboard::key::Named;
        use keyboard::{Key, Modifiers};
        assert_eq!(
            acts("key:shift+tab key:enter key:Ctrl+k key:1 key:nope key: key:shift"),
            [
                Act::Key(Pressed::Named(Named::Tab), Modifiers::SHIFT),
                Act::Key(Pressed::Named(Named::Enter), Modifiers::empty()),
                Act::Key(Pressed::Char('k'), Modifiers::CTRL),
                Act::Key(Pressed::Char('1'), Modifiers::empty()),
            ],
            "a stroke needs a key, and a key that is not known is left out"
        );
        // The window tells of the modifier first and lets it go last.
        let told = strokes(Pressed::Named(Named::Tab), Modifiers::SHIFT);
        assert_eq!(told.len(), 4);
        assert_eq!(told[0], Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::SHIFT)));
        assert!(matches!(&told[1], Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::Tab), modifiers, repeat: false, .. }) if modifiers.shift()));
        assert!(matches!(&told[2], Event::Keyboard(keyboard::Event::KeyReleased { key: Key::Named(Named::Tab), .. })));
        assert_eq!(told[3], Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::empty())));
        // A letter writes itself, in capitals under Shift, and nothing as a shortcut.
        let text = |events: Vec<Event>| match events.into_iter().find(|e| matches!(e, Event::Keyboard(keyboard::Event::KeyPressed { .. }))) {
            Some(Event::Keyboard(keyboard::Event::KeyPressed { text, .. })) => text.map(|t| t.to_string()),
            _ => None,
        };
        assert_eq!(text(strokes(Pressed::Char('a'), Modifiers::empty())).as_deref(), Some("a"));
        assert_eq!(text(strokes(Pressed::Char('a'), Modifiers::SHIFT)).as_deref(), Some("A"));
        assert_eq!(text(strokes(Pressed::Char('k'), Modifiers::CTRL)), None);
    }
}
