//! Arranging the dashboard (`DashboardPage.tsx`, `DashboardTile.tsx`, `NoteWidget.tsx` and
//! `LinksWidget.tsx` in the Electron app): its tiles are dragged to another place, made wider or
//! narrower and taken away, and notes and lists of links of the user's own stand between them.

use super::*;
use iced::widget::{Row, canvas, column, mouse_area, stack, text_editor};
use iced::{Background, Border, Rectangle, Size, Task, mouse};
use polaris_core::board::{Board, Kind, Target, Tile, Width, target};

/// The field for the address of a link.
const ADDRESS: &str = "dashboard-link";
/// So long may a name be.
const NAME: usize = 60;
/// The second line over a tile while the dashboard is arranged.
pub(super) const TOOLS: f32 = 40.0;

#[derive(Clone, Debug)]
pub enum BoardMsg {
    /// Begins the arranging, or ends it.
    Arrange(bool),
    /// Takes the last change back.
    Back,
    Reset,
    Add(Kind),
    Remove(String),
    Size(String, Width),
    /// One place later, else earlier.
    Step(String, bool),
    Title(String, String),
    /// A tile is on its way.
    Grab(String),
    /// The pointer came over a tile meanwhile, or left it.
    Over(String),
    Leave(String),
    Escape,
    /// Something happened in a note's field.
    Write(String, text_editor::Action),
    /// Opens the fields for a link in this tile, or closes them.
    AddLink(Option<String>),
    Label(String),
    Address(String),
    /// Adds the link that was typed.
    Keep,
    Unlink(String, usize),
}

/// The dashboard's arrangement, and what is being done to it.
#[derive(Default)]
pub struct Bench {
    pub board: Board,
    pub(super) editing: bool,
    /// What it was before each change since the arranging began.
    before: Vec<Board>,
    held: Option<String>,
    over: Option<String>,
    /// What is written in the notes, by the id of their tile.
    notes: HashMap<String, text_editor::Content>,
    adding: Option<Adding>,
    /// The tile that was added last comes into sight. The number tells one time from the next.
    sought: (u64, Option<String>),
}

/// A link that is being added to a tile.
#[derive(Default)]
struct Adding {
    tile: String,
    label: String,
    url: String,
    why: Option<&'static str>,
}

impl Bench {
    /// With the arrangement of the last time.
    pub fn new(kept: Option<&Board>) -> Bench {
        let mut bench = Bench { board: kept.cloned().map_or_else(Board::first, Board::tidy), ..Bench::default() };
        bench.open_notes();
        bench
    }

    /// Every note has a field, and no field is left without its note.
    fn open_notes(&mut self) {
        let Bench { board, notes, .. } = self;
        notes.retain(|id, _| board.tiles.iter().any(|tile| tile.id == *id));
        for (_, tile) in board.shown().filter(|(kind, _)| *kind == Kind::Note) {
            notes.entry(tile.id.clone()).or_insert_with(|| text_editor::Content::with_text(&tile.text));
        }
    }

    /// Something that can be taken back.
    fn change<T>(&mut self, change: impl FnOnce(&mut Board) -> T) {
        let before = self.board.clone();
        change(&mut self.board);
        if self.board != before {
            self.before.push(before);
            self.open_notes();
        }
    }

    /// Whether Escape has something to end here.
    pub fn busy(&self) -> bool {
        self.editing || self.adding.is_some()
    }

    pub fn dragging(&self) -> bool {
        self.held.is_some()
    }

    pub(super) fn sought(&self, still: bool) -> Option<crate::anim::Seek> {
        let (n, id) = &self.sought;
        id.as_ref().map(|id| crate::anim::Seek { n: *n, names: vec![tile_name(id)], ring: None, still })
    }

    /// The arranging ends, also with the page.
    pub fn rest(&mut self) {
        if self.busy() || self.dragging() {
            (self.editing, self.held, self.over, self.adding, self.sought.1) = (false, None, None, None, None);
            self.before.clear();
        }
    }
}

/// What opens the page of Polaris with this path. The paths are the Electron app's.
fn page_at(path: &str) -> Option<Msg> {
    let path = path.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
    Some(match path {
        "" | "/dashboard" => Msg::GoHome,
        "/usage" => Msg::GoUsage,
        "/pull-requests" => Msg::GoPulls,
        "/import" => Msg::GoImport,
        "/skills" => Msg::GoSkills,
        "/workspace" => Msg::GoWorkspace,
        "/tools" => Msg::GoTools,
        "/settings" => Msg::OpenSettings,
        _ => {
            let named = path.strip_prefix("/settings/")?;
            let section = Section::ALL.into_iter().find(|section| section.label().to_lowercase().replace(' ', "-") == named)?;
            Msg::GoSection(section)
        }
    })
}

impl App {
    pub(crate) fn board_update(&mut self, msg: BoardMsg) -> Task<Msg> {
        let bench = &mut self.bench;
        match msg {
            BoardMsg::Arrange(on) => {
                bench.rest();
                bench.editing = on;
            }
            BoardMsg::Back => {
                if let Some(mut board) = bench.before.pop() {
                    // The names are typed, not taken back.
                    for tile in &mut board.tiles {
                        if let Some(now) = bench.board.tile_mut(&tile.id) {
                            tile.title.clone_from(&now.title);
                        }
                    }
                    bench.board = board;
                    bench.open_notes();
                }
            }
            BoardMsg::Reset => bench.change(|board| *board = Board::first()),
            BoardMsg::Add(kind) => {
                let mut added = String::new();
                bench.change(|board| added = board.add(kind, now_secs()));
                bench.sought = (bench.sought.0 + 1, Some(added));
            }
            BoardMsg::Remove(id) => bench.change(|board| board.remove(&id)),
            BoardMsg::Size(id, width) => bench.change(|board| board.tile_mut(&id).map(|tile| tile.set_width(width))),
            BoardMsg::Step(id, later) => bench.change(|board| board.step(&id, later)),
            BoardMsg::Title(id, title) => {
                if let Some(tile) = bench.board.tile_mut(&id) {
                    tile.title = title.chars().take(NAME).collect();
                }
            }
            BoardMsg::Grab(id) => (bench.held, bench.over) = (Some(id), None),
            BoardMsg::Over(id) => bench.over = Some(id),
            BoardMsg::Leave(id) => bench.over = bench.over.take().filter(|over| *over != id),
            BoardMsg::Escape => {
                if bench.held.take().is_none() && bench.adding.take().is_none() {
                    bench.rest();
                }
                bench.over = None;
            }
            BoardMsg::Write(id, action) => {
                if let (Some(words), Some(tile)) = (bench.notes.get_mut(&id), bench.board.tile_mut(&id)) {
                    let edits = action.is_edit();
                    words.perform(action);
                    if edits {
                        let text = words.text();
                        // The field ends with a line break of its own.
                        tile.text = text.strip_suffix('\n').unwrap_or(&text).to_owned();
                    }
                }
            }
            BoardMsg::AddLink(tile) => {
                bench.adding = tile.map(|tile| Adding { tile, ..Adding::default() });
                if bench.adding.is_some() {
                    return iced::widget::operation::focus(ADDRESS);
                }
            }
            BoardMsg::Label(label) => {
                if let Some(adding) = &mut bench.adding {
                    adding.label = label.chars().take(NAME).collect();
                }
            }
            BoardMsg::Address(url) => {
                if let Some(adding) = &mut bench.adding {
                    (adding.url, adding.why) = (url, None);
                }
            }
            BoardMsg::Keep => {
                if let Some(adding) = &mut bench.adding
                    && let Some(tile) = bench.board.tile_mut(&adding.tile)
                {
                    match tile.add_link(&adding.label, &adding.url, |path| page_at(path).is_some()) {
                        Ok(()) => bench.adding = None,
                        Err(why) => adding.why = Some(why),
                    }
                }
            }
            BoardMsg::Unlink(id, n) => {
                if let Some(tile) = bench.board.tile_mut(&id).filter(|tile| n < tile.links.len()) {
                    tile.links.remove(n);
                }
            }
        }
        Task::none()
    }

    /// The button of the mouse was let go of: the tile that was dragged takes the place of the
    /// one under the pointer.
    pub(crate) fn board_drop(&mut self) {
        if let (Some(held), Some(over)) = (self.bench.held.take(), self.bench.over.take()) {
            self.bench.change(|board| board.put(&held, &over));
        }
    }

    /// At the right of the title bar.
    pub(crate) fn board_bar<'a>(&self, t: Tokens) -> El<'a> {
        let button = |label: &'static str, msg: BoardMsg| ui::btn(label).small().on(Msg::Board(msg));
        let bar = Row::new().spacing(4).align_y(Alignment::Center);
        if !self.bench.editing {
            return bar.push(button("Customize", BoardMsg::Arrange(true)).ghost().el(t)).into();
        }
        bar.push((!self.bench.before.is_empty()).then(|| button("Undo", BoardMsg::Back).ghost().el(t)))
            .push((!self.bench.board.is_first()).then(|| button("Reset layout", BoardMsg::Reset).ghost().el(t)))
            .push(button("Done", BoardMsg::Arrange(false)).primary().el(t))
            .into()
    }

    /// What stands over the tiles while they are arranged: how it is done, and what can be added.
    pub(super) fn board_help<'a>(&self, t: Tokens) -> El<'a> {
        let words = "Drag widgets to reorder them (or use their arrows), pick a size, remove what you do not need and add notes or links of your own. Kept on this computer.";
        let add = |kind: Kind| ui::btn(kind.title()).small().icon("plus").on(Msg::Board(BoardMsg::Add(kind))).el(t);
        let adds = self.bench.board.missing().into_iter().chain([Kind::Note, Kind::Links]).map(add);
        let label = container(text("Add widget").size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground)).center_y(t.s(24.0));
        let adds = Row::new().push(label).extend(adds).spacing(8).align_y(Alignment::Center).wrap().vertical_spacing(8);
        column![text(words).size(t.s(14.0)).color(t.muted_foreground), adds].spacing(12).into()
    }

    /// A tile while the dashboard is arranged. All of it can be dragged but its buttons, and what
    /// is in it only shows. `first`, `last`: where it stands.
    pub(super) fn loose_tile<'a>(&'a self, t: Tokens, kind: Kind, tile: &'a Tile, part: Part<'a>, first: bool, last: bool) -> El<'a> {
        let bench = &self.bench;
        let id = || tile.id.clone();
        let fits = part.tall == Tall::Fits;
        let height = if fits { Length::Shrink } else { Length::Fill };
        let name = if tile.title.trim().is_empty() { kind.title() } else { tile.title.trim() };

        let title: El<'a> = if kind.is_users() {
            let of = id();
            crate::fields::input(kind.title(), &tile.title, move |title| Msg::Board(BoardMsg::Title(of.clone(), title)), |field| {
                field.font(uifont::medium()).size(t.s(12.0)).padding([4, 8]).style(move |_, status| input_style(t, status))
            })
        } else {
            fit(part.title, t.s(12.0)).font(uifont::medium()).color(t.muted_foreground).width(Length::Fill).into()
        };
        let remove = ui::IconBtn::new("x").small().on(Msg::Board(BoardMsg::Remove(id()))).el(t, format!("Remove {name}"), None, Position::Top);
        let head = row![icon("grip-vertical", t.s(14.0), t.muted_foreground), title, remove].spacing(8).align_y(Alignment::Center);

        let of = id();
        let size = ghost_pick(t, Width::ALL, Some(tile.width()), move |width| Msg::Board(BoardMsg::Size(of.clone(), width))).width(t.s(112.0));
        let step = |glyph: &'static str, words: &str, later: bool, on: bool| {
            ui::IconBtn::new(glyph).small().on(on.then(|| Msg::Board(BoardMsg::Step(id(), later)))).el(t, format!("Move {name} {words}"), None, Position::Top)
        };
        let tools = row![size, space::horizontal(), step("chevron-left", "earlier", false, !first), step("chevron-right", "later", true, !last)].spacing(4).align_y(Alignment::Center);

        // A layer over what is in the tile takes the pointer.
        let hand = if bench.dragging() { mouse::Interaction::Grabbing } else { mouse::Interaction::Grab };
        let grab = Msg::Board(BoardMsg::Grab(id()));
        let body = container(part.body).padding(Padding { top: 0.0, right: 16.0, bottom: 16.0, left: 16.0 }).width(Length::Fill).height(height);
        let body = stack![body, mouse_area(space().width(Length::Fill).height(Length::Fill)).on_press(grab.clone()).interaction(hand)];
        let face = container(column![
            container(head).center_y(t.s(44.0)).padding(Padding { right: 10.0, left: 12.0, ..Padding::ZERO }).width(Length::Fill),
            container(tools).height(t.s(TOOLS)).padding(Padding { right: 10.0, left: 16.0, ..Padding::ZERO }).width(Length::Fill),
            body,
        ])
        .id(tile_name(&tile.id))
        .width(Length::Fill)
        .height(height)
        .clip(true);

        let held = bench.held.as_ref() == Some(&tile.id);
        let aim = bench.dragging() && !held && bench.over.as_ref() == Some(&tile.id);
        let veil = held.then(|| container(space()).width(Length::Fill).height(Length::Fill).style(move |_| surface(ui::fade(t.background, 0.55), Color::TRANSPARENT, TILE_RADIUS)));
        let edge = canvas(Edge { line: if aim { ui::fade(t.primary, 0.6) } else { t.muted_foreground.scale_alpha(0.4) }, ring: aim.then(|| ui::fade(t.primary, 0.25)) });
        let face = stack![face].push(veil).push(edge.width(Length::Fill).height(Length::Fill));
        let area = mouse_area(face).on_press(grab).interaction(hand);
        // Where it is only counts while one is on its way.
        if bench.dragging() { area.on_enter(Msg::Board(BoardMsg::Over(id()))).on_exit(Msg::Board(BoardMsg::Leave(id()))).into() } else { area.into() }
    }

    /// Words of the user's own. They are kept as they are typed.
    pub(super) fn note_part<'a>(&'a self, t: Tokens, tile: &'a Tile) -> Part<'a> {
        let body: El<'a> = match self.bench.notes.get(&tile.id) {
            None => space().into(),
            Some(words) => {
                let id = tile.id.clone();
                let act = move |action| Msg::Board(BoardMsg::Write(id.clone(), action));
                let field = text_editor(words)
                    .font(uifont::current())
                    .placeholder("Write anything: a plan, a reminder, a command you keep retyping…")
                    .on_action(act.clone())
                    .size(t.s(14.0))
                    .padding(0)
                    .height(Length::Shrink)
                    .min_height(t.s(112.0))
                    .style(move |_, _| text_editor::Style {
                        background: Background::Color(Color::TRANSPARENT),
                        border: Border::default(),
                        placeholder: ui::fade(t.muted_foreground, 0.6),
                        value: t.foreground,
                        selection: t.primary_subtle,
                    });
                crate::fields::editor(field, &tile.id, words, act)
            }
        };
        Part { title: named(Kind::Note, tile), action: None, body, tall: Tall::Fits }
    }

    /// Pages the user opens often: out in the web, or in Polaris. Nothing is fetched for them.
    pub(super) fn links_part<'a>(&'a self, t: Tokens, tile: &'a Tile) -> Part<'a> {
        let adding = self.bench.adding.as_ref().filter(|adding| adding.tile == tile.id);
        let mut body = Column::new().spacing(8);
        if tile.links.is_empty() && adding.is_none() {
            body = body.push(text("Pin the pages and sites you open every day.").size(t.s(14.0)).color(t.muted_foreground));
        }
        let title = named(Kind::Links, tile);
        let rows = tile.links.iter().enumerate().map(|(n, link)| {
            let (glyph, opens) = match target(&link.url) {
                Some(Target::Inside(path)) => ("arrow-right", page_at(&path)),
                Some(Target::Outside(url)) => ("arrow-up-right", Some(Msg::LinkClicked(url))),
                None => ("arrow-right", None),
            };
            let label = fit(link.label.as_str(), t.s(14.0)).color(t.foreground);
            let words: El<'a> = match link.hint() {
                Some(hint) => crate::fit::pair(label, fit(hint, t.s(12.0)).color(t.muted_foreground), 8.0).into(),
                None => label.width(Length::Fill).into(),
            };
            let line = row![icon(glyph, t.s(14.0), t.muted_foreground), container(words).width(Length::Fill)].spacing(8).align_y(Alignment::Center);
            let line = quiet(container(line).center_y(t.s(32.0)).padding(Padding { right: 32.0, left: 8.0, ..Padding::ZERO }).width(Length::Fill), opens, ui::fade(t.accent, 0.6), 10.0);
            let remove = ui::IconBtn::new("x").small().on(Msg::Board(BoardMsg::Unlink(tile.id.clone(), n))).el(t, format!("Remove {} from {title}", link.label), None, Position::Top);
            iced::widget::hover(line, container(remove).align_right(Length::Fill).center_y(Length::Fill).padding(Padding { right: 4.0, ..Padding::ZERO }))
        });
        if !tile.links.is_empty() {
            body = body.push(Column::with_children(rows));
        }
        body = body.push(match adding {
            None => container(ui::btn("Add link").ghost().small().icon("plus").on(Msg::Board(BoardMsg::AddLink(Some(tile.id.clone())))).el(t)).into(),
            Some(adding) => link_fields(t, adding),
        });
        Part { title, action: None, body: body.into(), tall: Tall::Fits }
    }
}

/// The name of a tile's face while it can be moved.
fn tile_name(id: &str) -> iced::widget::Id {
    format!("tile:{id}").into()
}

/// The name of one of the user's own tiles.
fn named(kind: Kind, tile: &Tile) -> String {
    let title = tile.title.trim();
    if title.is_empty() { kind.title().into() } else { title.into() }
}

fn link_fields<'a>(t: Tokens, adding: &'a Adding) -> El<'a> {
    let field = |hint: &str, value: &str, id: Option<&'static str>, on: fn(String) -> BoardMsg| {
        crate::fields::input(hint, value, move |typed| Msg::Board(on(typed)), |field| {
            let field = field.font(uifont::current()).size(t.s(13.0)).padding([6, 8]).on_submit(Msg::Board(BoardMsg::Keep)).style(move |_, status| input_style(t, status));
            match id {
                Some(id) => field.id(id),
                None => field,
            }
        })
    };
    let buttons = row![
        ui::btn("Cancel").ghost().small().on(Msg::Board(BoardMsg::AddLink(None))).el(t),
        ui::btn("Add").primary().small().on_maybe((!adding.url.trim().is_empty()).then_some(Msg::Board(BoardMsg::Keep))).el(t),
    ]
    .spacing(4);
    Column::new()
        .push(field("Label (optional)", &adding.label, None, BoardMsg::Label))
        .push(field("example.com or /usage", &adding.url, Some(ADDRESS), BoardMsg::Address))
        .push(adding.why.map(|why| text(why).size(t.s(12.0)).color(t.error_text)))
        .push(container(buttons).align_right(Length::Fill))
        .spacing(8)
        .into()
}

/// The dashed line around a tile that can be moved, and the ring around the one whose place the
/// dragged one would take.
struct Edge {
    line: Color,
    ring: Option<Color>,
}

impl canvas::Program<Msg> for Edge {
    type State = ();

    fn draw(&self, _: &(), renderer: &iced::Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let mut round = |inset: f32, color: Color, width: f32, dashes: &[f32]| {
            let size = Size::new(bounds.width - 2.0 * inset, bounds.height - 2.0 * inset);
            let path = canvas::Path::rounded_rectangle(iced::Point::new(inset, inset), size, (TILE_RADIUS - inset).into());
            let stroke = canvas::Stroke { style: color.into(), width, line_dash: canvas::LineDash { segments: dashes, offset: 0 }, ..Default::default() };
            frame.stroke(&path, stroke);
        };
        match self.ring {
            Some(ring) => {
                round(2.5, ring, 3.0, &[]);
                round(0.5, self.line, 1.0, &[]);
            }
            None => round(0.5, self.line, 1.0, &[4.0, 4.0]),
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alone::Hand;
    use iced::Point;
    use text_editor::{Action, Edit};

    #[test]
    fn a_path_leads_to_its_page() {
        assert!(matches!(page_at("/usage"), Some(Msg::GoUsage)));
        assert!(matches!(page_at("/usage/?tab=limits"), Some(Msg::GoUsage)));
        assert!(matches!(page_at("/settings/acp-agents"), Some(Msg::GoSection(Section::AcpAgents))));
        assert!(matches!(page_at("/"), Some(Msg::GoHome)));
        assert!(page_at("/settings/boats").is_none() && page_at("/boats").is_none());
    }

    #[test]
    fn the_dashboard_is_arranged() {
        crate::alone::run("dashboard::board::tests::in_the_app");
    }

    fn order(app: &App) -> Vec<&str> {
        app.bench.board.tiles.iter().map(|tile| tile.id.as_str()).collect()
    }

    fn tell(app: &mut App, msg: BoardMsg) {
        drop(app.update(Msg::Board(msg)));
    }

    #[ignore = "the_dashboard_is_arranged runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        if crate::alone::folder().is_none() {
            return;
        }
        let (mut app, _) = App::new();
        let app = &mut app;
        app.window = Size::new(1366.0, 1200.0);
        let mut hand = Hand::new().await;
        drop(app.update(Msg::GoHome));
        tell(app, BoardMsg::Arrange(true));
        // From the head of one tile to the middle of another.
        let mut drag = |app: &mut App, from: &str, to: &str| {
            let from = hand.find(app, &[tile_name(from)]).unwrap();
            let to = hand.find(app, &[tile_name(to)]).unwrap().center();
            let head = Point::new(from.x + 18.0, from.y + 22.0);
            hand.moves(app, head);
            hand.press(app, head);
            hand.moves(app, to);
            let aims = app.bench.over.clone();
            hand.release(app, to);
            drop(app.update(Msg::Panel(crate::panel::PanelMsg::Drag(false))));
            aims
        };
        assert_eq!(drag(app, "start", "usage").as_deref(), Some("usage"));
        assert_eq!(order(app)[..3], ["threads", "usage", "start"]);
        assert_eq!(drag(app, "pulls", "pulls"), None, "on itself");
        assert!(!app.bench.dragging());
        drag(app, "activity", "threads");
        assert_eq!(order(app)[..4], ["activity", "threads", "usage", "start"]);

        // Escape ends a drag first, then the arranging.
        tell(app, BoardMsg::Grab("start".into()));
        tell(app, BoardMsg::Over("activity".into()));
        drop(app.update(Msg::Escape));
        drop(app.update(Msg::Panel(crate::panel::PanelMsg::Drag(false))));
        assert_eq!((order(app)[0], app.bench.busy()), ("activity", true));

        // A note, a list, a tile less; what was changed last comes back.
        tell(app, BoardMsg::Add(Kind::Note));
        tell(app, BoardMsg::Add(Kind::Links));
        let (note, links) = (order(app)[7].to_owned(), order(app)[8].to_owned());
        tell(app, BoardMsg::Title(note.clone(), "Tides".into()));
        tell(app, BoardMsg::Remove("models".into()));
        tell(app, BoardMsg::Size(note.clone(), Width::Large));
        tell(app, BoardMsg::Reset);
        assert!(app.bench.board.is_first() && app.bench.notes.is_empty());
        tell(app, BoardMsg::Back);
        assert_eq!((order(app).len(), app.bench.notes.len()), (8, 1));
        drop(app.update(Msg::Escape));
        assert!(!app.bench.busy());

        // What is written and pinned.
        let write = |words: &str| BoardMsg::Write(note.clone(), Action::Edit(Edit::Paste(std::sync::Arc::new(words.into()))));
        tell(app, write("high at six\nlow at noon"));
        for (label, url) in [("Limits", "/usage"), ("", "localhost:4173/map"), ("Nowhere", "/boats")] {
            tell(app, BoardMsg::AddLink(Some(links.clone())));
            tell(app, BoardMsg::Label(label.into()));
            tell(app, BoardMsg::Address(url.into()));
            tell(app, BoardMsg::Keep);
        }
        assert!(app.bench.adding.as_ref().unwrap().why.is_some(), "no such page");
        drop(app.update(Msg::Escape));
        assert!(app.bench.adding.is_none());
        let kept = app.bench.board.clone();

        // It is there after a restart.
        app.store.save().unwrap();
        let (mut again, _) = App::new();
        assert_eq!(again.bench.board, kept);
        let tile = |id: &str| kept.tiles.iter().find(|tile| tile.id == id).unwrap();
        assert_eq!((tile(&note).text.as_str(), tile(&note).title.as_str(), tile(&note).width()), ("high at six\nlow at noon", "Tides", Width::Large));
        assert_eq!(again.bench.notes[&note].text().trim_end(), "high at six\nlow at noon");
        assert_eq!(tile(&links).links.iter().map(|link| link.url.as_str()).collect::<Vec<_>>(), ["/usage", "http://localhost:4173/map"]);
        // Another page ends the arranging.
        tell(&mut again, BoardMsg::Arrange(true));
        drop(again.update(Msg::GoUsage));
        assert!(!again.bench.busy());
    }
}
