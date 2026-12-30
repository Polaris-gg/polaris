//! The dashboard as somebody arranged it (`dashboardLayout.ts` in the Electron app): Polaris's own
//! tiles can be moved, made wider or narrower and taken away, and notes and lists of links be
//! added. It is kept with the window's arrangement.

use crate::browser;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// What a tile shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Start,
    Threads,
    Usage,
    Pulls,
    Activity,
    Models,
    Projects,
    /// Words of the user's own.
    Note,
    /// Pages the user opens often.
    Links,
}

impl Kind {
    /// Polaris's own, in the order they come in. The last two are not in the Electron app.
    pub const BUILT_IN: [Kind; 7] = [Kind::Start, Kind::Threads, Kind::Usage, Kind::Pulls, Kind::Activity, Kind::Models, Kind::Projects];

    /// The id of the tile. Those of the user's own get a number after it.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Start => "start",
            Kind::Threads => "threads",
            Kind::Usage => "usage",
            Kind::Pulls => "pulls",
            Kind::Activity => "activity",
            Kind::Models => "models",
            Kind::Projects => "projects",
            Kind::Note => "note",
            Kind::Links => "links",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::Start => "Start",
            Kind::Threads => "Threads",
            Kind::Usage => "Today",
            Kind::Pulls => "Pull requests",
            Kind::Activity => "Activity",
            Kind::Models => "Models used",
            Kind::Projects => "Models by project",
            Kind::Note => "Note",
            Kind::Links => "Links",
        }
    }

    /// Whether what is in it comes from the user, who can have as many of them as they like.
    pub fn is_users(self) -> bool {
        matches!(self, Kind::Note | Kind::Links)
    }

    /// What the tile with this id shows. `None`: this Polaris does not know it.
    pub fn of(id: &str) -> Option<Kind> {
        let numbered = |kind: &Kind| id.strip_prefix(kind.key()).is_some_and(|rest| rest.starts_with('-'));
        [Kind::Note, Kind::Links].into_iter().find(numbered).or_else(|| Self::BUILT_IN.into_iter().find(|kind| kind.key() == id))
    }
}

/// How many of the dashboard's six columns a tile takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Width {
    /// What suits the tile, which for some depends on how much there is to show.
    #[default]
    Auto,
    Small,
    Medium,
    Large,
    Full,
}

impl Width {
    pub const ALL: [Width; 5] = [Width::Auto, Width::Small, Width::Medium, Width::Large, Width::Full];

    /// 0: it is the tile's own.
    pub fn columns(self) -> u8 {
        match self {
            Width::Auto => 0,
            Width::Small => 2,
            Width::Medium => 3,
            Width::Large => 4,
            Width::Full => 6,
        }
    }
}

impl std::fmt::Display for Width {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Width::Auto => "Auto",
            Width::Small => "Small",
            Width::Medium => "Medium",
            Width::Large => "Large",
            Width::Full => "Full width",
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub url: String,
}

/// Where a link leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A page of Polaris, by its path: `/usage`.
    Inside(String),
    /// An address of the web.
    Outside(String),
}

/// Where somebody means to go with what they typed.
pub fn target(typed: &str) -> Option<Target> {
    let typed = typed.trim();
    if typed.starts_with('/') {
        return (!typed.starts_with("//")).then(|| Target::Inside(typed.to_owned()));
    }
    // What stands before a colon is a site only when a port follows: `mailto:` is none.
    let site = typed.split(['/', '?', '#']).next().unwrap_or_default();
    let named = site.rsplit_once(':').is_some_and(|(_, port)| !site.ends_with(']') && port.parse::<u16>().is_err());
    if named && !typed.contains("://") {
        return None;
    }
    browser::address(typed).map(Target::Outside)
}

impl Link {
    /// Where it leads in a few characters, to stand beside its name. `None`: the name says it.
    pub fn hint(&self) -> Option<String> {
        let hint = match target(&self.url)? {
            Target::Inside(path) => path,
            Target::Outside(url) => browser::host(&url).trim_start_matches("www.").to_owned(),
        };
        (!hint.is_empty() && !self.label.to_lowercase().contains(&hint.to_lowercase())).then_some(hint)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tile {
    #[serde(default)]
    pub id: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    columns: u8,
    /// The name the user gave a tile of their own.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
}

fn is_zero(columns: &u8) -> bool {
    *columns == 0
}

impl Tile {
    fn new(id: impl Into<String>) -> Tile {
        Tile { id: id.into(), ..Tile::default() }
    }

    pub fn width(&self) -> Width {
        Width::ALL.into_iter().find(|width| width.columns() == self.columns).unwrap_or_default()
    }

    pub fn set_width(&mut self, width: Width) {
        self.columns = width.columns();
    }

    /// Adds a link at the end. `has`: whether Polaris has the page with this path. `Err` says why
    /// it was not taken.
    pub fn add_link(&mut self, label: &str, typed: &str, has: impl Fn(&str) -> bool) -> Result<(), &'static str> {
        let to = match target(typed) {
            Some(Target::Inside(path)) if !has(&path) => None,
            to => to,
        };
        let Some(to) = to else { return Err("Use a web address (example.com) or an in-app path (/usage).") };
        if self.links.iter().any(|link| target(&link.url).as_ref() == Some(&to)) {
            return Err("That address is already in this list.");
        }
        let url = match to {
            Target::Inside(url) | Target::Outside(url) => url,
        };
        let label = if label.trim().is_empty() { browser::label(&url) } else { label.trim() };
        self.links.push(Link { label: label.to_owned(), url: url.clone() });
        Ok(())
    }
}

/// The tiles in their order. Each goes to the first gap, from the top, that it fits in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    #[serde(default)]
    pub tiles: Vec<Tile>,
    /// Polaris's own tiles that were there at some time. One of them that is missing was taken
    /// away; one that is not named here came with a newer Polaris.
    #[serde(default)]
    seen: Vec<String>,
}

impl Board {
    /// The arrangement everybody starts with.
    pub fn first() -> Board {
        Board::default().tidy()
    }

    /// A kept one, ready to be shown: every tile once, and at the end those of Polaris's own that
    /// it had not seen.
    pub fn tidy(mut self) -> Board {
        let mut known = HashSet::new();
        self.tiles.retain(|tile| known.insert(tile.id.clone()));
        for tile in &mut self.tiles {
            tile.links.retain(|link| target(&link.url).is_some());
        }
        for key in Kind::BUILT_IN.map(Kind::key) {
            if !self.seen.iter().any(|seen| seen == key) {
                self.seen.push(key.to_owned());
                if !known.contains(key) {
                    self.tiles.push(Tile::new(key));
                }
            }
        }
        self
    }

    /// Whether it stands as it came.
    pub fn is_first(&self) -> bool {
        let plain = |tile: &Tile, kind: Kind| tile.id == kind.key() && tile.columns == 0;
        self.tiles.len() == Kind::BUILT_IN.len() && self.tiles.iter().zip(Kind::BUILT_IN).all(|(tile, kind)| plain(tile, kind))
    }

    /// The tiles this Polaris can show.
    pub fn shown(&self) -> impl Iterator<Item = (Kind, &Tile)> {
        self.tiles.iter().filter_map(|tile| Some((Kind::of(&tile.id)?, tile)))
    }

    fn place(&self, id: &str) -> Option<usize> {
        self.tiles.iter().position(|tile| tile.id == id)
    }

    pub fn tile_mut(&mut self, id: &str) -> Option<&mut Tile> {
        self.tiles.iter_mut().find(|tile| tile.id == id)
    }

    /// Gives a tile the place that another one has.
    pub fn put(&mut self, id: &str, at: &str) {
        if let (Some(from), Some(to)) = (self.place(id), self.place(at)) {
            let tile = self.tiles.remove(from);
            self.tiles.insert(to, tile);
        }
    }

    /// Moves a tile by one place among those that are shown.
    pub fn step(&mut self, id: &str, later: bool) {
        let shown: Vec<&str> = self.shown().map(|(_, tile)| tile.id.as_str()).collect();
        let Some(at) = shown.iter().position(|shown| *shown == id) else { return };
        let next = if later { Some(at + 1) } else { at.checked_sub(1) };
        if let Some(other) = next.and_then(|next| shown.get(next)).map(|other| (*other).to_owned()) {
            self.put(id, &other);
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.tiles.retain(|tile| tile.id != id);
    }

    /// Those of Polaris's own that were taken away.
    pub fn missing(&self) -> Vec<Kind> {
        Kind::BUILT_IN.into_iter().filter(|kind| self.place(kind.key()).is_none()).collect()
    }

    /// Adds a tile at the end and says its id. `now`: the number for one of the user's own.
    pub fn add(&mut self, kind: Kind, now: u64) -> String {
        let id = if kind.is_users() {
            (now..).map(|n| format!("{}-{n}", kind.key())).find(|id| self.place(id).is_none()).unwrap_or_default()
        } else {
            kind.key().to_owned()
        };
        if self.place(&id).is_none() {
            self.tiles.push(Tile::new(id.clone()));
        }
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(board: &Board) -> Vec<&str> {
        board.tiles.iter().map(|tile| tile.id.as_str()).collect()
    }

    #[test]
    fn tiles_are_moved_taken_away_and_put_back() {
        let mut board = Board::first();
        assert_eq!(order(&board), ["start", "threads", "usage", "pulls", "activity", "models", "projects"]);
        assert!(board.is_first());
        // Dragged onto another one, a tile takes that one's place, from either side.
        board.put("start", "usage");
        assert_eq!(order(&board)[..4], ["threads", "usage", "start", "pulls"]);
        board.put("pulls", "threads");
        assert_eq!(order(&board)[..4], ["pulls", "threads", "usage", "start"]);
        assert!(!board.is_first());
        // By one place, and not over the ends.
        board.step("threads", false);
        board.step("threads", false);
        assert_eq!(order(&board)[..2], ["threads", "pulls"]);
        board.step("projects", true);
        assert_eq!(order(&board)[6], "projects");

        board.remove("usage");
        board.remove("models");
        assert_eq!(board.missing(), [Kind::Usage, Kind::Models]);
        assert_eq!(board.add(Kind::Usage, 7), "usage");
        board.add(Kind::Usage, 7);
        assert_eq!(order(&board), ["threads", "pulls", "start", "activity", "projects", "usage"], "at the end, and only once");
        // Two notes in one second are two notes.
        assert_eq!((board.add(Kind::Note, 7), board.add(Kind::Note, 7)), ("note-7".to_owned(), "note-8".to_owned()));
        assert_eq!(Kind::of("note-8"), Some(Kind::Note));

        // A width alone is a change, too.
        let mut wide = Board::first();
        wide.tile_mut("start").unwrap().set_width(Width::Large);
        assert_eq!((wide.is_first(), wide.tiles[0].width()), (false, Width::Large));
        wide.tile_mut("start").unwrap().set_width(Width::Auto);
        assert!(wide.is_first());
    }

    #[test]
    fn a_kept_arrangement_comes_back() {
        let mut board = Board::first();
        board.remove("activity");
        let note = board.add(Kind::Note, 3);
        board.tile_mut(&note).unwrap().text = "ring the harbor".into();
        board.put(&note, "start");
        let kept = serde_json::to_string(&board).unwrap();
        assert!(!kept.contains("columns") && !kept.contains("links"), "{kept}");
        let read: Board = serde_json::from_str(&kept).unwrap();
        assert_eq!(read.tidy(), board, "what was taken away stays away");

        // A tile that came with a newer Polaris is added at the end; one that this Polaris does
        // not know is kept, but not shown, and moving goes around it.
        let older = r#"{"tiles":[{"id":"usage","columns":5},{"id":"boat"},{"id":"start"},{"id":"usage"}],"seen":["start","usage","threads","pulls","activity","models"]}"#;
        let mut read = serde_json::from_str::<Board>(older).unwrap().tidy();
        assert_eq!(order(&read), ["usage", "boat", "start", "projects"]);
        assert_eq!(read.shown().map(|(kind, _)| kind).collect::<Vec<_>>(), [Kind::Usage, Kind::Start, Kind::Projects]);
        assert_eq!(read.tiles[0].width(), Width::Auto, "a width nobody can pick");
        read.step("start", false);
        assert_eq!(order(&read), ["start", "usage", "boat", "projects"]);
    }

    #[test]
    fn links_lead_out_or_to_a_page_of_polaris() {
        let out = |url: &str| Some(Target::Outside(url.to_owned()));
        assert_eq!(target(" example.com/docs "), out("https://example.com/docs"));
        assert_eq!(target("http://example.com"), out("http://example.com"));
        assert_eq!(target("localhost:5173/x"), out("http://localhost:5173/x"));
        assert_eq!(target("example.com:8080"), out("https://example.com:8080"));
        assert_eq!(target("/usage"), Some(Target::Inside("/usage".into())));
        for none in ["", "  ", "//example.com", "mailto:ann@example.com", "javascript:alert(1)", "file:///etc/hosts", "two words"] {
            assert_eq!(target(none), None, "{none:?}");
        }

        let mut tile = Tile::new("links-1");
        let has = |path: &str| path == "/usage";
        assert_eq!(tile.add_link("", "www.example.com/docs", has), Ok(()));
        assert_eq!(tile.add_link(" Limits ", "/usage", has), Ok(()));
        assert_eq!(tile.add_link("Board", "https://board.example.com/", has), Ok(()));
        assert!(tile.add_link("again", "https://www.example.com/docs", has).unwrap_err().contains("already"));
        assert!(tile.add_link("", "/nowhere", has).unwrap_err().contains("in-app path"));
        assert!(tile.add_link("", "ftp://example.com", has).is_err());
        let said: Vec<_> = tile.links.iter().map(|link| (link.label.as_str(), link.hint())).collect();
        assert_eq!(said, [("www.example.com/docs", None), ("Limits", Some("/usage".into())), ("Board", Some("board.example.com".into()))]);
    }
}
