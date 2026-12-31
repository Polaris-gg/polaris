//! Web pages in the right panel, each in a tab of its own (`PreviewView.tsx`,
//! `previewStateStore.ts` and `browserHistoryStore.ts` in the Electron app).
//!
//! Here: which tabs there are, and what is done with them. The browser that loads the pages is
//! `polaris_core::browser`: it starts with the first one, and ends a while after the last. A tab is
//! a thread's, as its terminals are: with another thread on screen it is put away, and its page
//! goes on. `browser_page.rs` draws a tab, and `page_view.rs` the page in it.

mod marks;

use crate::app::*;
use crate::browser_page::DEVICE_BAR;
use crate::notes::Tone;
use crate::pace::paced;
use crate::page_keys::{self, Own};
use crate::page_view::{self, Act, Fit, RAIL, Stage};
use crate::panel::Surface;
use crate::terminals::nowhere;
use iced::widget::image::Handle;
use iced::widget::operation::{focus, select_all};
use iced::widget::text_editor;
use iced::{Size, Task, mouse};
pub(crate) use marks::{Kept, Marking, tool_of, tools};
use polaris_core::browser::{self, Asks, Browser, List, Look, News, Place, Question, Recording, Tool, View, Visit};
use polaris_core::model::{NewPage, now_secs};
use polaris_core::platform::{self, Pick};
use polaris_core::ports::{Scan, Site};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The browser goes on for this long without a page: another one may be opened soon.
const LINGERS: Duration = Duration::from_secs(60);
/// The servers of this computer are looked for this often while a list of them is in sight.
const SCANS: Duration = Duration::from_secs(3);
/// What the zoom is now is said for this long (`ZoomIndicator.tsx`).
pub const ZOOM_SAID: Duration = Duration::from_millis(1500);
/// The steps of the zoom.
pub const ZOOMS: [f32; 17] = [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];
/// The least and the most a side of a page can have, and its area (`contracts/preview.ts`).
const SIDE: std::ops::RangeInclusive<u32> = 240..=3840;
const AREA: u32 = 3840 * 2160;
/// The sizes a site's sign is drawn at: in a tab, and in a list.
pub const SIGNS: [f32; 2] = [12.0, 16.0];

/// Screens to try a page on (`previewViewport.ts`).
pub const DEVICES: [(&str, u32, u32); 17] = [
    ("iPhone SE", 375, 667),
    ("iPhone XR", 414, 896),
    ("iPhone 12 Pro", 390, 844),
    ("iPhone 14 Pro Max", 430, 932),
    ("Pixel 7", 412, 915),
    ("Samsung Galaxy S8+", 360, 740),
    ("Samsung Galaxy S20 Ultra", 412, 915),
    ("iPad Mini", 768, 1024),
    ("iPad Air", 820, 1180),
    ("iPad Pro", 1024, 1366),
    ("Surface Pro 7", 912, 1368),
    ("Surface Duo", 540, 720),
    ("Galaxy Z Fold 5", 344, 882),
    ("Asus Zenbook Fold", 853, 1280),
    ("Samsung Galaxy A51/71", 412, 914),
    ("Nest Hub", 1024, 600),
    ("Nest Hub Max", 1280, 800),
];

/// What can be done with a tab's page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deed {
    Back,
    Forward,
    Reload,
    /// The same without what was kept of it.
    ReloadAll,
    /// Opens it in the system's browser.
    Outside,
    /// Takes a picture of what is in view. With Shift the page is recorded instead, until this is
    /// done once more.
    Shoot,
    /// Parts of it are pointed at for the agent, or not any more. With this tool; and what was
    /// marked goes into the message, which is sent with `true`.
    Mark,
    Tool(Tool),
    Take(bool),
    /// Shows the page as large as a device's, or in all the room again.
    Devices,
    Preset(Option<usize>),
    /// The sides change places.
    Rotate,
    /// The sides keep their proportion.
    Lock,
    /// Takes the size that was typed.
    Resize,
    Wear(Look),
    Larger,
    Smaller,
    Plain,
    ClearCookies,
    ClearCache,
    /// What to do about a page that could not be loaded.
    Details,
    /// Starts the browser again.
    Restart,
}

/// A browser that was started, or why it was not, for whoever takes it first.
pub type Parcel = Arc<Mutex<Option<Result<Browser, String>>>>;

#[derive(Clone, Debug)]
pub enum WebMsg {
    /// Shows a page of the thread, or a new tab for one, or hides it.
    Flip,
    /// The browser that was started with this number is there.
    Up(u32, Parcel),
    /// What the browser with this number tells of a tab. Nothing: there is something new to draw.
    News(u32, Option<(u32, News)>),
    Act(u32, Act),
    /// One of the app's own keys, on the page that has the focus.
    Key(Own),
    Do(u32, Deed),
    /// The address got the focus, or lost it.
    Address(u32, bool),
    Typed(u32, String),
    /// Goes to what was typed.
    Go(u32),
    /// Goes to this address.
    Visit(u32, String),
    /// Takes a page off a project's list: (project, address).
    Forget(String, String),
    /// A side of the page is typed: (0 the width, 1 the height).
    Side(u32, usize, String),
    /// What is typed as the answer to a page, and the answer.
    Word(u32, String),
    Answer(u32, bool),
    /// Picks from the list that is open, or closes it.
    Choose(Option<usize>),
    /// The files a page asked for.
    Files(u32, Vec<PathBuf>),
    /// What is said about the marks on a page, and what was marked.
    Said(u32, text_editor::Action),
    Marked(Box<Kept>),
    /// The picture that was taken is in this file.
    Kept(Result<PathBuf, String>),
    /// Puts such a picture into the clipboard, or shows its file in its folder.
    CopyShot(PathBuf),
    ShotCopied(PathBuf, Result<(), String>),
    ShowShot(PathBuf),
    Found(Vec<Site>),
    /// Links are to open beside the chat, or in the system's browser.
    Links(bool),
    /// New tabs begin like this.
    Begin(NewPage),
    /// Pages are recorded like this.
    Films(Recording),
    /// Time has passed: look whether there is something to do.
    Look,
}

/// A page that is as large as a device's.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// Its place in [`DEVICES`]. Nothing: the size is the user's own.
    pub preset: Option<usize>,
    pub size: (u32, u32),
    /// The proportion that is kept.
    pub ratio: Option<f32>,
    /// What stands in the two fields while they are typed in.
    pub typed: Option<[String; 2]>,
}

fn sized((width, height): (u32, u32)) -> (u32, u32) {
    let width = width.clamp(*SIDE.start(), *SIDE.end());
    (width, height.clamp(*SIDE.start(), (*SIDE.end()).min(AREA / width)))
}

/// The size of a page whose sides were pulled to these lengths; `None`: this one was not. With a
/// proportion to keep, the side that was pulled further says how long the other one is
/// (`resizeBrowserViewportFromRail`).
pub(crate) fn pulled_size(now: (u32, u32), to: (Option<f32>, Option<f32>), ratio: Option<f32>) -> (u32, u32) {
    let (least, most, area) = (*SIDE.start() as f32, *SIDE.end() as f32, AREA as f32);
    let was = (now.0 as f32, now.1 as f32);
    let (width, height) = (to.0.unwrap_or(was.0), to.1.unwrap_or(was.1));
    let far = ((width - was.0).abs(), (height - was.1).abs());
    if let Some(ratio) = ratio {
        let width = if far.0 / was.0 >= far.1 / was.1 { width } else { height * ratio };
        let width = width.round().min(most.min(most * ratio).min((area * ratio).sqrt()).floor()).max(least.max(least * ratio).ceil());
        return (width as u32, (width / ratio).round() as u32);
    }
    let [width, height] = [width, height].map(|side| side.round().clamp(least, most) as u32);
    match width * height <= AREA {
        true => (width, height),
        false if far.0 >= far.1 => (AREA / height, height),
        false => (width, AREA / width),
    }
}

impl Device {
    fn own(size: (u32, u32)) -> Device {
        Device { preset: None, size: sized(size), ratio: None, typed: None }
    }

    /// What is in the two fields.
    pub fn fields(&self) -> [String; 2] {
        self.typed.clone().unwrap_or_else(|| [self.size.0, self.size.1].map(|n| n.to_string()))
    }

    /// The size that is typed, if a page can have it.
    pub fn typed_size(&self) -> Option<(u32, u32)> {
        let [width, height] = self.fields().map(|side| side.trim().parse::<u32>().ok().filter(|n| SIDE.contains(n)));
        width.zip(height).filter(|(w, h)| w * h <= AREA)
    }

    /// One side is typed. The other follows while the proportion is kept.
    fn type_side(&mut self, side: usize, typed: String) {
        let mut fields = self.fields();
        if let (Some(ratio), Some(n)) = (self.ratio, typed.trim().parse::<u32>().ok().filter(|n| SIDE.contains(n))) {
            let other = if side == 0 { n as f32 / ratio } else { n as f32 * ratio };
            fields[1 - side] = (other.round() as u32).clamp(*SIDE.start(), *SIDE.end()).to_string();
        }
        fields[side] = typed;
        self.typed = Some(fields);
    }

    /// Takes the size that is typed, or forgets it when a page cannot have it.
    fn resize(&mut self) {
        if let Some(size) = self.typed_size().filter(|size| *size != self.size) {
            (self.size, self.preset) = (size, None);
        }
        self.typed = None;
    }

    fn pick(&mut self, preset: Option<usize>) {
        self.typed = None;
        self.preset = preset;
        if let Some((_, width, height)) = preset.and_then(|n| DEVICES.get(n)) {
            self.size = (*width, *height);
            self.ratio = self.ratio.map(|_| *width as f32 / *height as f32);
        }
    }

    fn rotate(&mut self) {
        self.resize();
        self.size = (self.size.1, self.size.0);
        self.ratio = self.ratio.map(|ratio| 1.0 / ratio);
    }

    fn lock(&mut self) {
        let (width, height) = self.typed_size().unwrap_or(self.size);
        self.ratio = if self.ratio.is_some() { None } else { Some(width as f32 / height as f32) };
    }
}

/// The step after this zoom, or the one before it.
fn stepped(zoom: f32, larger: bool) -> f32 {
    if larger { ZOOMS.into_iter().find(|z| *z > zoom + 0.001) } else { ZOOMS.into_iter().rev().find(|z| *z < zoom - 0.001) }.unwrap_or(zoom)
}

/// A site's sign at each of the [`SIGNS`].
pub type Sign = [Handle; 2];

/// Draws a sign at the sizes it is needed in: one that the window made smaller would be ragged.
fn sign(png: &[u8], dots: f32) -> Option<Sign> {
    let picture = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.into_rgba8();
    Some(SIGNS.map(|size| {
        let px = (size * dots).round().max(1.0) as u32;
        let small = image::imageops::resize(&picture, px, px, image::imageops::FilterType::CatmullRom);
        Handle::from_rgba(px, px, small.into_raw())
    }))
}

/// A page in the panel.
pub struct Tab {
    pub id: u32,
    /// The thread it is of: the first one, where several agents work together.
    thread: String,
    /// The project that remembers where it was.
    pub project: String,
    /// Where it is. Without an address nothing was opened in it yet.
    pub place: Place,
    pub pointer: mouse::Interaction,
    pub stage: Arc<Stage>,
    /// What stands in the address while that has the focus.
    pub typed: Option<String>,
    pub zoom: f32,
    /// When that was changed last.
    pub zoomed: Option<Instant>,
    pub look: Look,
    /// The one the browser was told.
    worn: Option<Look>,
    pub device: Option<Device>,
    /// What the page wants to know before it goes on, and what is typed for it.
    pub asks: Option<(Question, String)>,
    /// The list of a field that is open.
    pub list: Option<List>,
    /// Parts of it are pointed at.
    pub marks: Option<Marking>,
    /// It is being recorded.
    pub filmed: bool,
    /// What can be done about a page that is not there is in sight.
    pub details: bool,
    /// The browser has it.
    there: bool,
    /// It is in sight, with a page or without.
    seen: bool,
    /// The browser was told that, and takes pictures of it.
    shown: bool,
}

impl Tab {
    fn new(id: u32, thread: String, project: String) -> Tab {
        Tab {
            id,
            thread,
            project,
            place: Place::default(),
            pointer: mouse::Interaction::default(),
            stage: Arc::default(),
            typed: None,
            zoom: 1.0,
            zoomed: None,
            look: Look::System,
            worn: None,
            device: None,
            asks: None,
            list: None,
            marks: None,
            filmed: false,
            details: false,
            there: false,
            seen: false,
            shown: false,
        }
    }

    /// It begins as the user wants new ones to.
    fn begin(&mut self, page: &NewPage) {
        self.zoom = page.zoom.map_or(1.0, |zoom| f32::from(zoom) / 100.0);
        self.look = page.dark.map_or(Look::System, |dark| if dark { Look::Dark } else { Look::Light });
        let device = page.device.as_ref().and_then(|name| DEVICES.iter().position(|device| device.0 == name));
        self.device = device.map(|n| {
            let mut device = Device::own((0, 0));
            device.pick(Some(n));
            device
        });
    }

    /// It came in sight, or went. The browser hears of it with a page that it has.
    fn stands(&mut self, seen: bool) -> Option<bool> {
        self.seen = seen;
        (self.there && std::mem::replace(&mut self.shown, seen) != seen).then_some(seen)
    }

    /// The look its page has beside a dark app or a light one, if the browser does not know yet:
    /// without one of its own it is the app's (`themeSource` in the Electron app).
    fn wears(&mut self, dark: bool) -> Option<Look> {
        let look = match self.look {
            Look::System if dark => Look::Dark,
            Look::System => Look::Light,
            own => own,
        };
        (self.there && self.worn.replace(look) != Some(look)).then_some(look)
    }

    /// Nothing was opened in it yet.
    pub fn is_empty(&self) -> bool {
        self.place.url.is_empty()
    }

    pub fn fit(&self) -> Fit {
        Fit { device: self.device.as_ref().map(|d| d.size), ratio: self.device.as_ref().and_then(|d| d.ratio), zoom: self.zoom }
    }

    /// What it is called.
    pub fn title(&self) -> &str {
        match (self.place.title.as_str(), browser::host(&self.place.url)) {
            ("", "") => "Browser",
            ("", host) => host,
            (title, _) => title,
        }
    }
}

/// Whether there is a browser to show pages with.
#[derive(Default)]
enum Engine {
    #[default]
    Off,
    Starting,
    On(Browser),
    /// None of those that could be used is installed.
    Missing,
    /// It did not start, or it ended by itself.
    Failed(String),
}

/// Why no page can be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble<'a> {
    Missing,
    Failed(&'a str),
}

type Stages = Arc<Mutex<HashMap<u32, Arc<Stage>>>>;

#[derive(Default)]
pub struct Web {
    /// Numbers the tabs and the browsers that are started.
    count: u32,
    tabs: Vec<Tab>,
    engine: Engine,
    /// The number of the browser there is now.
    run: u32,
    /// Where the browser's side finds what a tab draws.
    stages: Stages,
    /// The signs of the sites that were open, by their hosts.
    signs: HashMap<String, Sign>,
    /// The page that gets the keys back once nothing covers the window any more.
    back: Option<u32>,
    /// What answers on this computer, and what looks for it. Nothing: it was not looked yet.
    pub sites: Option<Vec<Site>>,
    scan: Arc<Mutex<Scan>>,
    scanning: bool,
    scanned: Option<Instant>,
    /// A [`WebMsg::Look`] is on its way for the next time.
    waiting: bool,
    /// Since when there is no page.
    idle: Option<Instant>,
}

pub fn is_page(s: &Surface) -> bool {
    matches!(s, Surface::Browser(_))
}

/// The name that the address of this tab has for the focus.
pub fn address_id(tab: u32) -> iced::widget::Id {
    format!("page-address-{tab}").into()
}

/// The name of the field a page's question is answered in.
pub const ANSWER_ID: &str = "page-answer";

fn later(wait: Duration, msg: Msg) -> Task<Msg> {
    Task::perform(async move { tokio::time::sleep(wait).await }, move |()| msg.clone())
}

/// What the browser has to tell: its pictures go to their stages at once, and the window hears of
/// them no more than once a frame.
fn feed(run: u32, stages: Stages) -> (impl Fn(u32, News) + Send + Sync + 'static, Task<Msg>) {
    let (pace, news) = paced(Option::is_none, move |what| Msg::Web(WebMsg::News(run, what)));
    let tell = move |tab: u32, what: News| {
        let News::Picture(png) = &what else { return pace.say(Some((tab, what))) };
        let Some(stage) = stages.lock().unwrap().get(&tab).cloned() else { return };
        if let Ok(picture) = image::load_from_memory_with_format(png, image::ImageFormat::Png) {
            let picture = picture.into_rgba8();
            stage.canvas.lock().unwrap().show(picture.dimensions(), picture.into_raw());
            pace.say(None);
        }
    };
    (tell, news)
}

/// What stands for a picture of a page among the things that say "Copied!".
pub fn shot_mark(file: &Path) -> String {
    format!("picture:{}", file.display())
}

/// What a picture or a recording of a page is called: after its site, and when it was made.
fn named(host: &str, at: u64) -> String {
    let host: String = host.chars().map(|c| if c.is_alphanumeric() || c == '.' { c } else { '-' }).collect();
    format!("{host}-{at}")
}

/// Writes a picture of a page into Polaris's folder.
fn keep(dir: &Path, host: &str, at: u64, png: &[u8]) -> Result<PathBuf, String> {
    let file = dir.join(named(host, at) + ".png");
    std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&file, png)).map_err(|e| e.to_string())?;
    Ok(file)
}

impl Web {
    pub fn get(&self, id: u32) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    fn get_mut(&mut self, id: u32) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    /// The sign of the site that this address is of, if a page of it was open.
    pub fn sign_of(&self, url: &str) -> Option<&Sign> {
        self.signs.get(browser::host(url))
    }

    pub fn browser(&self) -> Option<&Browser> {
        if let Engine::On(browser) = &self.engine { Some(browser) } else { None }
    }

    pub fn starting(&self) -> bool {
        matches!(self.engine, Engine::Starting)
    }

    pub fn trouble(&self) -> Option<Trouble<'_>> {
        match &self.engine {
            Engine::Missing => Some(Trouble::Missing),
            Engine::Failed(why) => Some(Trouble::Failed(why)),
            _ => None,
        }
    }

    fn add(&mut self, thread: String, project: String) -> u32 {
        self.count += 1;
        let tab = Tab::new(self.count, thread, project);
        self.stages.lock().unwrap().insert(tab.id, tab.stage.clone());
        self.tabs.push(tab);
        self.idle = None;
        self.count
    }

    /// A tab was closed.
    pub(crate) fn close(&mut self, id: u32) {
        self.tabs.retain(|tab| tab.id != id);
        self.stages.lock().unwrap().remove(&id);
        if self.back == Some(id) {
            self.back = None;
        }
        if let Some(browser) = self.browser() {
            browser.close(id);
        }
        if self.tabs.is_empty() {
            self.idle = Some(Instant::now());
        }
    }

    /// The tab that is in sight and asks something, or has a list open.
    fn seen(&self, what: impl Fn(&Tab) -> bool) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.seen && what(tab))
    }

    /// The page in sight that has a question.
    pub fn asking(&self) -> Option<u32> {
        self.seen(|tab| tab.asks.is_some()).map(|tab| tab.id)
    }

    /// The same, if the keys were that page's: only then is it in the way of what is typed.
    pub fn asks_for_keys(&self) -> bool {
        self.asking().is_some_and(|id| self.back == Some(id) || page_view::focused() == Some(id))
    }

    pub fn listing(&self) -> Option<&Tab> {
        self.seen(|tab| tab.list.is_some())
    }

    /// Ends the browser, and what it knows of the tabs. `gone`: waits for its end, after which its
    /// files are in nobody's hands.
    pub(crate) fn end(&mut self, gone: bool) {
        if let Engine::On(browser) = std::mem::take(&mut self.engine)
            && gone
        {
            browser.end();
        }
        self.lost();
    }

    /// The browser is gone: the tabs have to be opened anew.
    fn lost(&mut self) {
        for tab in &mut self.tabs {
            (tab.there, tab.shown, tab.worn, tab.asks, tab.list, tab.marks, tab.filmed) = (false, false, None, None, None, None, false);
            tab.place.loading = false;
        }
    }

    /// Opens what waits for the browser.
    fn open_all(&mut self, room: View) {
        let Engine::On(browser) = &self.engine else { return };
        for tab in self.tabs.iter_mut().filter(|tab| !tab.there && !tab.is_empty()) {
            browser.open(tab.id, &tab.place.url, tab.stage.view().unwrap_or(room));
            (tab.there, tab.place.loading, tab.place.failed) = (true, true, None);
        }
    }
}

impl App {
    /// Whether pages can be shown here: a browser for them runs, or is installed.
    pub(crate) fn web_works(&self) -> bool {
        self.web.browser().is_some() || browser::find().is_some()
    }

    /// Where the browser keeps what sites leave behind, and where pictures of pages go.
    fn web_dir(&self, what: &str) -> PathBuf {
        polaris_core::store::home_dir().join("browser").join(what)
    }

    /// How large a page is that was not in sight yet: it has the panel for itself.
    fn web_room(&self) -> View {
        let (t, dots) = (self.tokens(), crate::bot::scale().max(0.5));
        let room = Size::new(self.surface_room(), self.window.height - t.s(crate::view::BAR) - t.s(crate::browser_page::BAR) - 3.0);
        View::filling(((room.width * dots).round().max(1.0) as u32, (room.height * dots).round().max(1.0) as u32), dots)
    }

    /// Starts a browser unless there is one. What waits for it is opened once it answers.
    fn web_start(&mut self) -> Task<Msg> {
        if matches!(self.web.engine, Engine::Starting | Engine::On(_)) {
            return Task::none();
        }
        self.web.lost();
        let Some(program) = browser::find() else {
            self.web.engine = Engine::Missing;
            return Task::none();
        };
        self.web.count += 1;
        let run = self.web.count;
        (self.web.run, self.web.engine) = (run, Engine::Starting);
        let profile = self.web_dir("profile");
        let (tell, news) = feed(run, self.web.stages.clone());
        let start = async move { tokio::task::spawn_blocking(move || Browser::start(&program, &profile, tell).map_err(|e| e.to_string())).await.unwrap_or_else(|e| Err(e.to_string())) };
        Task::batch([news, Task::perform(start, move |started| Msg::Web(WebMsg::Up(run, Arc::new(Mutex::new(Some(started))))))])
    }

    /// One more tab, with a page or empty.
    pub(crate) fn web_new(&mut self, url: Option<String>) -> Task<Msg> {
        let Some((thread, project)) = self.term_thread().map(str::to_owned).zip(self.active_project_id()) else { return Task::none() };
        let id = self.web.add(thread, project);
        if let Some(tab) = self.web.get_mut(id) {
            tab.begin(&self.store.state.settings.new_page);
        }
        self.show_surface(Surface::Browser(id));
        match url {
            Some(url) => self.web_go(id, url),
            // The browser is ready by the time an address is typed, or it is said why there is none.
            None => Task::batch([self.web_start(), focus(address_id(id))]),
        }
    }

    /// Opens a link: where the user wants links of the web, and `outside` in the system's browser.
    pub(crate) fn open_link(&mut self, url: String, outside: bool) -> Task<Msg> {
        // Links come from model output: open web and mail links only, never
        // file:// or app-specific schemes that could launch other programs.
        let web = !browser::host(&url).is_empty();
        if !web && !url.get(..7).is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:")) {
            self.say(Tone::Warn, "This link was not opened", "Polaris only opens http, https and mailto links.");
        } else if web && !outside && self.settings().links_inside && self.term_thread().is_some() && !self.modal_open() && self.web_works() {
            return self.web_open(url);
        } else {
            platform::open_url(&url);
        }
        Task::none()
    }

    /// Shows a page: in the tab that has it, else in a new one.
    pub(crate) fn web_open(&mut self, url: String) -> Task<Msg> {
        let there = self.web.tabs.iter().find(|tab| Some(tab.thread.as_str()) == self.term_thread() && tab.place.url.trim_end_matches('/') == url.trim_end_matches('/')).map(|tab| tab.id);
        let Some(id) = there else { return self.web_new(Some(url)) };
        self.show_surface(Surface::Browser(id));
        // Its server may have been started again since.
        self.web_do(id, Deed::Reload)
    }

    fn web_go(&mut self, id: u32, url: String) -> Task<Msg> {
        let room = self.web_room();
        let Some(tab) = self.web.get_mut(id) else { return Task::none() };
        (tab.typed, tab.details, tab.list) = (None, false, None);
        tab.place = Place { url: url.clone(), title: String::new(), loading: true, failed: None, ..tab.place };
        if !tab.there {
            self.web.open_all(room);
        } else if let Some(browser) = self.web.browser() {
            browser.go(id, &url);
        }
        self.web_start()
    }

    /// The tab of the page in sight that the user works with.
    fn web_in_view(&self) -> Option<u32> {
        if let Some(Surface::Browser(id)) = self.panel.active { Some(id) } else { None }
    }

    fn web_do(&mut self, id: u32, deed: Deed) -> Task<Msg> {
        // The menu stays open for another step of the zoom.
        let steps = matches!(deed, Deed::Larger | Deed::Smaller | Deed::Plain);
        if !steps && self.popup.as_ref().is_some_and(|p| matches!(p.kind, PopupKind::Page(_) | PopupKind::Devices(_))) {
            self.popup = None;
        }
        if let Deed::Take(send) = deed {
            self.marks_take(id, send);
            return Task::none();
        }
        let t = self.tokens();
        let (room, bar, inks) = (self.web_room(), t.s(DEVICE_BAR), [t.primary, t.primary_foreground].map(marks::css));
        let (films, how) = (self.web_dir("recordings"), self.settings().recording);
        let Web { tabs, engine, .. } = &mut self.web;
        let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id) else { return Task::none() };
        let running = if let Engine::On(browser) = engine { tab.there.then_some(&*browser) } else { None };
        match deed {
            Deed::Back | Deed::Forward => {
                if let Some(browser) = running {
                    if deed == Deed::Back { browser.back(id) } else { browser.forward(id) }
                }
            }
            Deed::Reload | Deed::ReloadAll => match running {
                Some(browser) => {
                    // It says so by itself, but only once the server answers.
                    (tab.place.loading, tab.place.failed) = (true, None);
                    browser.reload(id, deed == Deed::ReloadAll);
                }
                None => return self.web_start(),
            },
            Deed::Restart => return self.web_start(),
            Deed::Outside => platform::open_url(&tab.place.url),
            Deed::Shoot => {
                let Some(browser) = running else { return Task::none() };
                if tab.filmed {
                    // It counts as recorded until its file is there.
                    browser.end_recording(id);
                } else if crate::keys::shift_held() {
                    tab.filmed = browser.record(id, films.join(named(browser::host(&tab.place.url), now_secs())), how, &inks[0]);
                } else {
                    browser.shoot(id);
                }
            }
            Deed::Mark | Deed::Tool(_) => {
                let Some(browser) = running else {
                    tab.marks = None;
                    return Task::none();
                };
                let tool = if let Deed::Tool(tool) = deed { Some(tool) } else { tab.marks.is_none().then(Tool::default) };
                let begun = browser.mark(id, tool, &inks[0], &inks[1]);
                match tool.filter(|_| begun) {
                    Some(tool) => tab.marks.get_or_insert_default().tool = tool,
                    None => tab.marks = None,
                }
                // Its keys are the tools' now.
                return focus(page_view::id(id));
            }
            Deed::Take(_) => {}
            Deed::Devices => {
                // As large as the room it has beside the edges and under the toolbar.
                let (now, zoom) = (tab.stage.view().unwrap_or(room).page, tab.zoom);
                let less = |side: u32, by: f32| (side as f32 - by / zoom).max(1.0) as u32;
                tab.device = if tab.device.is_some() { None } else { Some(Device::own((less(now.0, 2.0 * RAIL), less(now.1, RAIL + bar)))) };
            }
            Deed::Preset(_) | Deed::Rotate | Deed::Lock | Deed::Resize => {
                if let Some(device) = &mut tab.device {
                    match deed {
                        Deed::Preset(n) => device.pick(n),
                        Deed::Rotate => device.rotate(),
                        Deed::Lock => device.lock(),
                        _ => device.resize(),
                    }
                }
            }
            Deed::Wear(look) => tab.look = look,
            Deed::Larger | Deed::Smaller | Deed::Plain => {
                tab.zoom = if deed == Deed::Plain { 1.0 } else { stepped(tab.zoom, deed == Deed::Larger) };
                tab.zoomed = Some(Instant::now());
                return later(ZOOM_SAID, Msg::Nothing);
            }
            Deed::ClearCookies => {
                if let Some(browser) = running {
                    browser.clear_cookies();
                    self.say(Tone::Good, "Cookies cleared", "Sites you signed in to here do not know you any more.");
                }
            }
            Deed::ClearCache => {
                if let Some(browser) = running {
                    browser.clear_cache(id);
                    self.say(Tone::Good, "Cache cleared", "");
                }
            }
            Deed::Details => tab.details = !tab.details,
        }
        Task::none()
    }

    pub(crate) fn web_update(&mut self, msg: WebMsg) -> Task<Msg> {
        match msg {
            WebMsg::Flip => {
                if self.settings().show_right_panel && self.panel.shown().iter().any(is_page) {
                    self.panel.maximized = false;
                    return Task::batch([self.update_inner(Msg::Toggle(Flag::RightPanel)), focus(COMPOSER_ID)]);
                }
                let Some(there) = self.panel.active.filter(is_page).or(self.panel.tabs.iter().copied().rfind(is_page)) else { return self.web_new(None) };
                self.show_surface(there);
            }
            WebMsg::Up(run, parcel) => {
                let Some(started) = parcel.lock().ok().and_then(|mut parcel| parcel.take()) else { return Task::none() };
                if run != self.web.run || !self.web.starting() {
                    return Task::none();
                }
                self.web.engine = started.map_or_else(Engine::Failed, Engine::On);
                let room = self.web_room();
                self.web.open_all(room);
            }
            WebMsg::News(run, Some((_, News::Ended))) if run == self.web.run => {
                // What it was ended for by the app is known already.
                if self.web.browser().is_some() {
                    self.web.engine = Engine::Failed("The browser ended.".into());
                    self.web.lost();
                }
            }
            WebMsg::News(run, Some((id, news))) if run == self.web.run => return self.web_news(id, news),
            WebMsg::News(..) => {}
            // `web_sync` does the rest.
            WebMsg::Look => self.web.waiting = false,
            WebMsg::Act(id, act) => match act {
                Act::Back => return self.web_do(id, Deed::Back),
                Act::Forward => return self.web_do(id, Deed::Forward),
                Act::Tool(tool) => return self.web_do(id, Deed::Tool(tool)),
                Act::Unmark => return self.web_do(id, Deed::Mark),
                Act::Size(width, height) => {
                    if let Some(device) = self.web.get_mut(id).and_then(|tab| tab.device.as_mut()) {
                        (device.size, device.preset, device.typed) = ((width, height), None, None);
                    }
                }
            },
            WebMsg::Key(own) => {
                let Some(id) = page_view::focused().or(self.web_in_view()) else { return Task::none() };
                return match own {
                    Own::Address => focus(address_id(id)),
                    Own::Reload => self.web_do(id, Deed::Reload),
                    Own::Larger => self.web_do(id, Deed::Larger),
                    Own::Smaller => self.web_do(id, Deed::Smaller),
                    Own::Plain => self.web_do(id, Deed::Plain),
                };
            }
            WebMsg::Do(id, deed) => return self.web_do(id, deed),
            WebMsg::Address(id, focused) => {
                let Some(tab) = self.web.get_mut(id) else { return Task::none() };
                tab.typed = focused.then(|| tab.place.url.clone());
                if focused {
                    return select_all(address_id(id));
                }
            }
            WebMsg::Typed(id, typed) => {
                if let Some(tab) = self.web.get_mut(id) {
                    tab.typed = Some(typed);
                }
            }
            WebMsg::Go(id) => {
                let Some(typed) = self.web.get(id).and_then(|tab| tab.typed.clone()) else { return Task::none() };
                match browser::address(&typed) {
                    Some(url) => return Task::batch([self.web_go(id, url), focus(page_view::id(id))]),
                    None if typed.trim().is_empty() => {}
                    None => self.say(Tone::Warn, "That is not an address", "Type one like localhost:3000 or example.com."),
                }
            }
            WebMsg::Visit(id, url) => return Task::batch([self.web_go(id, url), focus(page_view::id(id))]),
            WebMsg::Forget(project, url) => {
                if let Some(p) = self.store.state.projects.iter_mut().find(|p| p.id == project) {
                    p.pages.retain(|page| page.url != url);
                    self.save_soon = true;
                }
            }
            WebMsg::Side(id, side, typed) => {
                if let Some(device) = self.web.get_mut(id).and_then(|tab| tab.device.as_mut()) {
                    device.type_side(side, typed);
                }
            }
            WebMsg::Word(id, words) => {
                if let Some((_, typed)) = self.web.get_mut(id).and_then(|tab| tab.asks.as_mut()) {
                    *typed = words;
                }
            }
            WebMsg::Answer(id, yes) => {
                if let Some((_, typed)) = self.web.get_mut(id).and_then(|tab| tab.asks.take())
                    && let Some(browser) = self.web.browser()
                {
                    browser.answer(id, yes, &typed);
                }
            }
            WebMsg::Choose(number) => {
                let Some(id) = self.web.listing().map(|tab| tab.id) else { return Task::none() };
                if let Some(tab) = self.web.get_mut(id) {
                    tab.list = None;
                }
                if let Some(browser) = self.web.browser() {
                    browser.pick(id, number);
                }
            }
            WebMsg::Files(id, files) => {
                if let Some(browser) = self.web.browser() {
                    browser.files(id, &files);
                }
            }
            WebMsg::Said(id, action) => {
                if let Some(marks) = self.web.get_mut(id).and_then(|tab| tab.marks.as_mut()) {
                    marks.say(action);
                }
            }
            WebMsg::Marked(kept) => return self.marks_kept(*kept),
            WebMsg::Kept(Ok(file)) => self.show_shot(file),
            WebMsg::Kept(Err(why)) => self.failed("Could not save the screenshot", why),
            WebMsg::CopyShot(file) => {
                let copy = platform::copy_picture(file.clone());
                return Task::perform(copy, move |done| Msg::Web(WebMsg::ShotCopied(file.clone(), done)));
            }
            WebMsg::ShotCopied(file, Ok(())) => return self.copied_now(shot_mark(&file)),
            WebMsg::ShotCopied(_, Err(why)) => self.failed("Could not copy the screenshot", why),
            WebMsg::ShowShot(file) => return self.reveal_file(file),
            WebMsg::Links(inside) => {
                self.store.state.settings.links_inside = inside;
                self.persist();
            }
            WebMsg::Begin(page) => {
                self.store.state.settings.new_page = page;
                self.persist();
            }
            WebMsg::Films(how) => {
                self.store.state.settings.recording = how;
                self.persist();
            }
            WebMsg::Found(sites) => {
                (self.web.sites, self.web.scanning, self.web.scanned) = (Some(sites), false, Some(Instant::now()));
            }
        }
        Task::none()
    }

    /// A page was recorded. Its tab, or the whole browser, may be gone by now.
    fn web_filmed(&mut self, id: u32, file: Option<PathBuf>, why: Option<String>) {
        if let Some(tab) = self.web.get_mut(id) {
            tab.filmed = false;
        }
        if let Some(why) = why {
            self.failed(if file.is_some() { "The recording broke off" } else { "Could not record the page" }, why);
        }
        if let Some(file) = file {
            self.show_film(file);
        }
    }

    fn web_news(&mut self, id: u32, news: News) -> Task<Msg> {
        let news = match news {
            News::Recorded(file, why) => {
                self.web_filmed(id, file, why);
                return Task::none();
            }
            news => news,
        };
        let dots = crate::bot::scale().max(0.5) * self.tokens().scale;
        let Some(tab) = self.web.get_mut(id) else { return Task::none() };
        match news {
            News::Place(place) => {
                if place.url != tab.place.url {
                    (tab.list, tab.details) = (None, false);
                }
                let done = !place.loading && place.failed.is_none() && (tab.place.loading || place.url != tab.place.url || place.title != tab.place.title);
                tab.place = place;
                if done {
                    let (project, place) = (tab.project.clone(), tab.place.clone());
                    if let Some(p) = self.store.state.projects.iter_mut().find(|p| p.id == project) {
                        browser::remember(&mut p.pages, &place.url, &place.title, now_secs());
                        self.save_soon = true;
                    }
                }
            }
            News::Icon(png) => {
                if let Some(sign) = sign(&png, dots) {
                    let host = browser::host(&tab.place.url).to_owned();
                    self.web.signs.insert(host, sign);
                }
            }
            News::Pointer(name) => tab.pointer = page_keys::pointer(&name),
            News::Asks(question) => {
                let first = question.first.clone();
                tab.asks = Some((question, first));
            }
            News::Settled => tab.asks = None,
            News::List(list) => tab.list = Some(list),
            News::Marks(at, count) => return self.marks_told(id, at, count),
            News::Unmarked => tab.marks = None,
            News::Marked(marked) => return self.marks_there(id, marked.map(|marked| *marked)),
            News::Files { many } => {
                let (what, title) = if many { (Pick::Files, "Choose files for the page") } else { (Pick::File, "Choose a file for the page") };
                return Task::perform(platform::pick(what, title, &[]), move |files| Msg::Web(WebMsg::Files(id, files)));
            }
            News::Opened { target } => {
                let (thread, project) = (tab.thread.clone(), tab.project.clone());
                let seen = tab.seen;
                let new = self.web.add(thread, project);
                let room = self.web_room();
                let view = self.web.get(id).and_then(|tab| tab.stage.view()).unwrap_or(room);
                if let Some(tab) = self.web.get_mut(new) {
                    (tab.there, tab.place.loading, tab.place.url) = (true, true, "about:blank".into());
                }
                if let Some(browser) = self.web.browser() {
                    browser.adopt(new, target, view);
                }
                // Where the page it came from is out of sight, so is this one.
                self.open_beside(Surface::Browser(id), Surface::Browser(new), seen);
            }
            News::Copied(words) => return iced::clipboard::write(words),
            News::Shot(png) => {
                let host = browser::host(&tab.place.url).to_owned();
                let (dir, at) = (self.web_dir("pictures"), now_secs());
                return Task::perform(async move { tokio::task::spawn_blocking(move || keep(&dir, &host, at, &png)).await.unwrap_or_else(|e| Err(e.to_string())) }, |kept| Msg::Web(WebMsg::Kept(kept)));
            }
            News::Download(name) => {
                tab.place.loading = false;
                let what = if name.is_empty() { "The file".to_owned() } else { format!("\u{201c}{name}\u{201d}") };
                self.say(Tone::Warn, "Downloads are not saved here", format!("{what} can be saved from your own browser: open the page there."));
            }
            News::Closed => self.close_anywhere(Surface::Browser(id)),
            // It is on its stage already, and of the others something was made before.
            News::Picture(_) | News::Recorded(..) | News::Ended => {}
        }
        Task::none()
    }

    /// Runs after every message: pages whose thread is gone are closed, the browser takes pictures
    /// of those in sight, and it ends when there has been none for a while.
    pub(crate) fn web_sync(&mut self) -> Task<Msg> {
        if self.web.tabs.is_empty() {
            let Some(since) = self.web.idle.filter(|_| !matches!(self.web.engine, Engine::Off)) else { return Task::none() };
            if since.elapsed() >= LINGERS {
                self.web.end(false);
                return Task::none();
            }
            return self.web_wait(LINGERS.saturating_sub(since.elapsed()));
        }
        let gone: Vec<u32> = self.web.tabs.iter().filter(|tab| self.thread(&tab.thread).is_none()).map(|tab| tab.id).collect();
        for id in gone {
            self.close_anywhere(Surface::Browser(id));
        }
        let in_sight = if self.term_thread().is_some() && self.settings().show_right_panel { self.panel.shown() } else { vec![] };
        let dark = self.tokens().dark;
        let Web { tabs, engine, .. } = &mut self.web;
        let mut empty = None;
        for tab in tabs.iter_mut() {
            let seen = in_sight.contains(&Surface::Browser(tab.id));
            if let Engine::On(browser) = engine {
                if let Some(look) = tab.wears(dark) {
                    browser.look(tab.id, look);
                }
                if let Some(shown) = tab.stands(seen) {
                    browser.show(tab.id, shown);
                }
            } else {
                tab.seen = seen;
            }
            // A list goes when its field is out of sight.
            if !seen && tab.list.take().is_some()
                && let Engine::On(browser) = engine
            {
                browser.pick(tab.id, None);
            }
            if seen && tab.is_empty() {
                empty = Some(tab.project.clone());
            }
        }
        let mut tasks = vec![];
        if let Some(project) = empty {
            tasks.push(self.web_scan(&project));
        }
        // A menu, a dialog or a question gets the keys, and the page has them again after it.
        if self.keys_taken() {
            if let Some(id) = page_view::focused() {
                self.web.back = Some(id);
                let typed = self.web.get(id).and_then(|tab| tab.asks.as_ref()).is_some_and(|(question, _)| question.kind == Asks::Text);
                tasks.push(if typed { focus(ANSWER_ID) } else { nowhere() });
            }
        } else if let Some(id) = self.web.back.take()
            && self.web.get(id).is_some_and(|tab| tab.seen)
        {
            tasks.push(focus(page_view::id(id)));
        }
        Task::batch(tasks)
    }

    /// Comes back to [`App::web_sync`] after this time, unless that is to be anyway.
    fn web_wait(&mut self, wait: Duration) -> Task<Msg> {
        if std::mem::replace(&mut self.web.waiting, true) { Task::none() } else { later(wait, Msg::Web(WebMsg::Look)) }
    }

    /// Looks for the servers of this computer, unless that was done a moment ago.
    fn web_scan(&mut self, project: &str) -> Task<Msg> {
        if self.web.scanning {
            return Task::none();
        }
        if let Some(left) = self.web.scanned.and_then(|at| SCANS.checked_sub(at.elapsed())).filter(|left| !left.is_zero()) {
            return self.web_wait(left);
        }
        let wanted: Vec<String> = self.project(project).map(|p| p.scripts.iter().filter_map(|s| s.url.clone()).collect()).unwrap_or_default();
        self.web.scanning = true;
        let scan = self.web.scan.clone();
        let look = async move { tokio::task::spawn_blocking(move || scan.lock().map(|mut scan| scan.look(&wanted)).unwrap_or_default()).await.unwrap_or_default() };
        Task::perform(look, |sites| Msg::Web(WebMsg::Found(sites)))
    }

    /// The addresses of a project's list, the newest first.
    pub(crate) fn web_recent(&self, project: &str) -> &[Visit] {
        self.project(project).map(|p| p.pages.as_slice()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_zoom_goes_in_steps_to_its_ends() {
        assert_eq!([stepped(1.0, true), stepped(1.0, false), stepped(5.0, true), stepped(0.25, false)], [1.1, 0.9, 5.0, 0.25]);
        assert_eq!((stepped(1.05, true), stepped(1.05, false)), (1.1, 1.0));
    }

    #[test]
    fn a_tab_begins_as_the_user_wants_new_ones_to() {
        let mut tab = Tab::new(1, "t".into(), "p".into());
        tab.begin(&NewPage::default());
        assert!(tab.fit().device.is_none() && tab.zoom == 1.0 && tab.look == Look::System);
        tab.begin(&NewPage { device: Some("iPad Mini".into()), zoom: Some(67), dark: Some(false) });
        assert_eq!((tab.fit().device, tab.zoom, tab.look), (Some((768, 1024)), 0.67, Look::Light));
        // From there the zoom goes on in its steps.
        assert_eq!(stepped(tab.zoom, true), 0.75);
        // One that a later version names, and this one does not know.
        tab.begin(&NewPage { device: Some("iPhone 40".into()), ..NewPage::default() });
        assert_eq!(tab.device, None);
    }

    #[test]
    fn a_page_has_the_size_that_is_typed() {
        let mut device = Device::own((100, 9000));
        assert_eq!(device.size, (240, 3840), "within what a page can have");
        device.type_side(0, "8".into());
        assert_eq!((device.typed_size(), device.fields()), (None, ["8".to_owned(), "3840".to_owned()]));
        device.resize();
        assert_eq!((device.size, device.typed.is_none()), ((240, 3840), true));
        device.type_side(0, "390".into());
        device.type_side(1, "844".into());
        device.resize();
        assert_eq!((device.size, device.preset), ((390, 844), None));
        // Too much in all.
        device.type_side(0, "3840".into());
        device.type_side(1, "3000".into());
        assert_eq!(device.typed_size(), None);
    }

    #[test]
    fn a_page_is_pulled_no_further_than_it_can_be() {
        let now = (1000, 800);
        assert_eq!(pulled_size(now, (Some(1200.4), None), None), (1200, 800));
        assert_eq!(pulled_size(now, (Some(100.0), Some(9000.0)), None), (240, 3840));
        // Too much in all: the side that was pulled further gives way.
        assert_eq!(pulled_size((3800, 2100), (Some(3840.0), Some(2600.0)), None), (3840, 2160));
        assert_eq!(pulled_size((3000, 2700), (Some(3840.0), Some(2700.0)), None), (3072, 2700));
        // In proportion, whichever side is pulled.
        assert_eq!(pulled_size((400, 800), (Some(500.0), None), Some(0.5)), (500, 1000));
        assert_eq!(pulled_size((400, 800), (Some(410.0), Some(1000.0)), Some(0.5)), (500, 1000));
        assert_eq!([Some(10.0), Some(9999.0)].map(|to| pulled_size((400, 800), (to, None), Some(0.5))), [(240, 480), (1920, 3840)]);
        for ratio in [0.0625, 0.3, 1.0, 1.7777, 16.0] {
            for to in [1.0, 700.0, 99_999.0] {
                let (width, height) = pulled_size((400, 400), (Some(to), None), Some(ratio));
                assert!(SIDE.contains(&width) && SIDE.contains(&height) && width * height <= AREA + 3840, "{ratio} {to}: {width} {height}");
            }
        }
    }

    #[test]
    fn a_devices_sides_can_be_kept_in_proportion_and_change_places() {
        let mut device = Device::own((500, 500));
        device.pick(Some(7));
        assert_eq!((DEVICES[7].0, device.size), ("iPad Mini", (768, 1024)));
        device.lock();
        device.type_side(0, "384".into());
        assert_eq!(device.fields(), ["384", "512"].map(str::to_owned));
        device.rotate();
        assert_eq!((device.size, device.ratio, device.preset), ((512, 384), Some(1024.0 / 768.0), None));
        device.pick(Some(0));
        assert_eq!((device.size, device.ratio), ((375, 667), Some(375.0 / 667.0)));
        device.rotate();
        assert_eq!((device.size, device.preset), ((667, 375), Some(0)), "it is the same device, held another way");
        device.lock();
        assert_eq!(device.ratio, None);
        device.pick(None);
        assert_eq!(device.size, (667, 375), "the own size begins as the last one was");
    }

    #[test]
    fn a_tab_is_called_what_its_page_is() {
        let mut tab = Tab::new(1, "t".into(), "p".into());
        assert_eq!((tab.title(), tab.is_empty()), ("Browser", true));
        tab.place.url = "http://localhost:5173/a?b".into();
        assert_eq!(tab.title(), "localhost:5173");
        tab.place.title = "Vite App".into();
        assert_eq!(tab.title(), "Vite App");
    }

    #[test]
    fn the_browser_hears_of_a_page_in_sight_once_it_has_it() {
        let mut tab = Tab::new(1, "t".into(), "p".into());
        assert_eq!(tab.stands(true), None, "nothing was opened in it");
        tab.there = true;
        assert_eq!([tab.stands(true), tab.stands(true), tab.stands(false), tab.stands(true)], [Some(true), None, Some(false), Some(true)]);
        // The browser ended, and has it again.
        let mut web = Web { tabs: vec![tab], ..Web::default() };
        web.lost();
        assert_eq!(web.tabs[0].stands(true), None);
        web.tabs[0].there = true;
        assert_eq!(web.tabs[0].stands(true), Some(true));
    }

    #[test]
    fn a_page_looks_as_the_app_does_unless_it_has_its_own() {
        let mut tab = Tab::new(1, "t".into(), "p".into());
        assert_eq!(tab.wears(true), None, "nothing was opened in it");
        tab.there = true;
        assert_eq!([tab.wears(true), tab.wears(true), tab.wears(false)], [Some(Look::Dark), None, Some(Look::Light)]);
        tab.look = Look::Dark;
        assert_eq!([tab.wears(false), tab.wears(true)], [Some(Look::Dark), None]);
    }

    #[test]
    fn the_browser_goes_on_for_a_while_without_a_page() {
        let mut web = Web::default();
        let one = web.add("t".into(), "p".into());
        let two = web.add("t".into(), "p".into());
        assert!(one != two && web.idle.is_none() && web.stages.lock().unwrap().len() == 2);
        web.back = Some(two);
        web.close(two);
        assert!(web.back.is_none() && web.idle.is_none() && web.get(two).is_none());
        web.close(one);
        assert!(web.idle.is_some() && web.stages.lock().unwrap().is_empty());
        web.add("t".into(), "p".into());
        assert!(web.idle.is_none());
    }

    #[test]
    fn a_question_is_only_in_the_way_of_keys_that_were_the_pages() {
        let mut web = Web::default();
        let id = web.add("t".into(), "p".into());
        let tab = web.get_mut(id).unwrap();
        tab.asks = Some((Question { kind: Asks::Yes, words: "Sure?".into(), first: String::new() }, String::new()));
        assert_eq!(web.asking(), None, "it is out of sight");
        web.get_mut(id).unwrap().seen = true;
        assert_eq!((web.asking(), web.asks_for_keys()), (Some(id), false));
        web.back = Some(id);
        assert!(web.asks_for_keys());
        web.lost();
        assert_eq!(web.asking(), None, "nobody waits for the answer any more");
    }

    #[test]
    fn a_picture_is_kept_under_the_name_of_its_site() {
        let dir = std::env::temp_dir().join(format!("polaris-page-shot-{}", std::process::id()));
        let file = keep(&dir, "localhost:5173", 12, b"png").unwrap();
        assert_eq!(file.file_name().unwrap(), "localhost-5173-12.png");
        assert_eq!(std::fs::read(&file).unwrap(), b"png");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_recording_is_told_when_its_page_is_gone_too() {
        crate::alone::run("browser_tab::tests::a_page_is_recorded");
    }

    #[ignore = "`a_recording_is_told_when_its_page_is_gone_too` runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_is_recorded() {
        let Some(dir) = crate::alone::folder() else { return };
        use crate::notes::What;
        use polaris_core::model::ProviderKind;
        let work = dir.join("harbor");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        let thread = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        let tabs = [(); 2].map(|()| app.web.add(thread.clone(), project.clone()));
        // Without a browser there is nothing to record.
        drop(app.web_do(tabs[0], Deed::Shoot));
        assert!(!app.web.get(tabs[0]).unwrap().filmed);
        for &id in &tabs {
            app.web.get_mut(id).unwrap().filmed = true;
        }
        app.web.close(tabs[1]);
        let run = app.web.run;
        let mut recorded = |id: u32, file: Option<&str>, why: Option<&str>| {
            let before = app.notes.latest();
            drop(app.update(Msg::Web(WebMsg::News(run, Some((id, News::Recorded(file.map(PathBuf::from), why.map(str::to_owned))))))));
            let said = app.notes.list.iter().filter(|note| note.id > before).map(|note| match &note.what {
                What::Film { file } => file.display().to_string(),
                What::Word { title, .. } => title.clone(),
                _ => String::new(),
            });
            (said.collect::<Vec<_>>(), app.web.get(id).map(|tab| tab.filmed))
        };
        assert_eq!(recorded(tabs[0], Some("one.mp4"), None), (vec!["one.mp4".to_owned()], Some(false)));
        assert_eq!(recorded(tabs[1], Some("two.mp4"), Some("The browser ended.")), (vec!["The recording broke off".to_owned(), "two.mp4".to_owned()], None));
        assert_eq!(recorded(tabs[0], None, Some("This browser does not make videos.")).0, ["Could not record the page"]);
        // The settings of recordings are kept, and only when they are others than at first.
        let kept = |app: &App| serde_json::to_value(&app.store.state.settings).unwrap()["recording"].clone();
        assert!(kept(&app).is_null());
        drop(app.update(Msg::Web(WebMsg::Films(Recording { keys: true, ..Recording::default() }))));
        assert_eq!(kept(&app), serde_json::json!({"rate": 30, "keys": true, "presses": false}));
    }

    #[test]
    fn a_sign_is_drawn_as_large_as_it_is_seen() {
        let mut png = std::io::Cursor::new(vec![]);
        image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 10, 10, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let sizes = sign(png.get_ref(), 1.5).unwrap().map(|sign| if let Handle::Rgba { width, height, .. } = sign { (width, height) } else { (0, 0) });
        assert_eq!(sizes, [(18, 18), (24, 24)]);
        assert!(sign(b"no picture", 1.0).is_none());
    }
}
