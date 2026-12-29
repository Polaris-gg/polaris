//! Web pages beside the chat. Polaris has no web engine: it uses a browser of the Chromium family
//! that is installed on this computer, without a window and with a profile of its own, and shows
//! the pictures that one takes of its pages.
//!
//! The two talk over a pair of pipes (the DevTools protocol), so there is no port that a page or
//! another program could use. [`Talk`] keeps what is known of each tab and makes [`News`] for the
//! window of what the browser says.

use crate::attachment::unbase64;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Error, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A tab, by the number the window gave it. 0 is the browser itself.
pub type Tab = u32;

/// How long the browser may take to start: it can be a while on a computer with much to do.
const START: Duration = Duration::from_secs(30);
/// How long it may take to end before it is stopped.
const END: Duration = Duration::from_secs(5);
/// A page may copy something this long after a press on it, as in the browser itself.
const PRESSED: Duration = Duration::from_secs(5);
/// So many of the pages a project had open are kept, and so much of a title.
const VISITS: usize = 50;
const TITLE: usize = 512;

/// How large a page is, and its picture.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    /// What the page is laid out for.
    pub page: (u32, u32),
    /// The picture, in pixels of the screen.
    pub pixels: (u32, u32),
    /// Pixels of the screen for each of the page: the window's scale times the zoom.
    pub scale: f32,
}

impl View {
    /// Of a page that fills so many pixels.
    pub fn filling(pixels: (u32, u32), scale: f32) -> View {
        let laid = |n: u32| (n as f32 / scale).ceil().max(1.0) as u32;
        View { page: (laid(pixels.0), laid(pixels.1)), pixels: (pixels.0.max(1), pixels.1.max(1)), scale }
    }
}

/// Where a tab is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub url: String,
    pub title: String,
    pub loading: bool,
    /// Whether there is a page to go back to, and forward.
    pub back: bool,
    pub forward: bool,
    /// Why there is no page, in the browser's words: `ERR_CONNECTION_REFUSED`.
    pub failed: Option<String>,
}

/// What a page wants to know before it goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub kind: Asks,
    pub words: String,
    /// What a [`Asks::Text`] begins with.
    pub first: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asks {
    /// Only to be read.
    Seen,
    Yes,
    Text,
    /// Whether to leave a page that says it has unsaved work.
    Leave,
}

/// A `<select>` that was pressed. The browser would open its list in a window of its own, which is
/// not in the picture, so the window shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct List {
    /// Where the field is on the page: left, top, width, height.
    pub at: [f32; 4],
    pub choices: Vec<Choice>,
    pub chosen: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// Its number in the page's list.
    pub number: usize,
    pub words: String,
    /// The heading it is under.
    pub group: String,
    pub off: bool,
}

/// What the window has to hear of.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// How the page looks now: a PNG file. The next one is taken after this was dealt with.
    Picture(Vec<u8>),
    Place(Place),
    /// The site's sign, a PNG file.
    Icon(Vec<u8>),
    /// How the pointer looks, by its name in CSS.
    Pointer(String),
    Asks(Question),
    /// The question is no longer of interest.
    Settled,
    /// The page wants files. [`Browser::files`] gives them.
    Files { many: bool },
    List(List),
    /// The page opened another one, which [`Browser::adopt`] makes a tab.
    Opened { target: String },
    /// What [`Browser::copy`] and [`Browser::shoot`] asked for.
    Copied(String),
    Shot(Vec<u8>),
    /// The page wanted to save a file with this name. It was not let.
    Download(String),
    /// The page closed itself.
    Closed,
    /// The browser ended (tab 0).
    Ended,
}

/// The keys held during something.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub alt: bool,
    pub ctrl: bool,
    /// ⌘ on a Mac, the Windows key.
    pub meta: bool,
    pub shift: bool,
}

impl Held {
    fn bits(self) -> u8 {
        u8::from(self.alt) | u8::from(self.ctrl) << 1 | u8::from(self.meta) << 2 | u8::from(self.shift) << 3
    }
}

/// A key as pages hear of it: `a`, `KeyA`, 65.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Key {
    pub down: bool,
    pub again: bool,
    pub key: String,
    pub code: String,
    pub number: u32,
    /// What it types.
    pub text: Option<String>,
    pub keypad: bool,
    pub held: Held,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl Button {
    fn name(self) -> &'static str {
        match self {
            Button::Left => "left",
            Button::Right => "right",
            Button::Middle => "middle",
            Button::Back => "back",
            Button::Forward => "forward",
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// What the mouse does over a page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mouse {
    Moved,
    Left,
    /// With the number of the click: 2 is a double click's second.
    Pressed(Button, u8),
    Released(Button, u8),
    /// Pixels of the page, to the right and down.
    Rolled(f32, f32),
}

/// The colors a page is asked to have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    System,
    Light,
    Dark,
}

/// What to do with an answer.
enum Then {
    Nothing,
    Started,
    Made,
    Attached,
    /// To this address.
    Went(String),
    /// How often to ask again: there is none in the moment one page takes the other's place.
    History(u8),
    Ready,
    Tree,
    Reason,
    Moved,
    Rolled,
    Icon,
    Pasted(String),
    Shot,
}

#[derive(Default)]
struct Page {
    /// What the browser calls it, and the line to it. Empty until it is there.
    target: String,
    session: String,
    /// What it is to be told once there is a line, and once it heard how it is to be.
    early: Vec<(&'static str, Value, Then)>,
    waits: bool,
    /// Another page opened it: it goes its own way.
    adopted: bool,
    shown: bool,
    view: View,
    /// What it hears when it asks whether the reader wants it dark. Empty: what the system says.
    look: &'static str,
    place: Place,
    told: Place,
    /// The pages it was on.
    been: Vec<i64>,
    now: usize,
    /// Moves go one at a time, and so does the wheel: a slow page would have a queue of them.
    moving: bool,
    move_to: Option<Value>,
    rolling: bool,
    roll_by: Option<(Value, f32, f32)>,
    /// The mouse: which buttons are down, where it is, and where it was pressed.
    down: u8,
    at: (f32, f32),
    /// When a button or a key was pressed on it last.
    pressed: Option<Instant>,
    /// What is being dragged across the page.
    dragged: Option<Value>,
    /// The field that wants files, and where the list that is open can be picked from.
    wants: Option<i64>,
    listing: Option<i64>,
}

impl Page {
    fn is_there(&self) -> bool {
        !self.session.is_empty() && !self.waits
    }
}

/// Both sides' view of the talk.
struct Talk {
    /// `None`: it is over.
    out: Option<Sender<Vec<u8>>>,
    last: u64,
    asked: BTreeMap<u64, (Tab, Then)>,
    pages: BTreeMap<Tab, Page>,
    /// Pictures that were shown since: (line, number).
    seen: Vec<(String, i64)>,
    /// The browser answers.
    started: bool,
    /// What it calls itself towards sites, unless that is its own name.
    agent: Option<Value>,
}

impl Talk {
    fn new(out: Sender<Vec<u8>>) -> Talk {
        Talk { out: Some(out), last: 0, asked: BTreeMap::new(), pages: BTreeMap::new(), seen: Vec::new(), started: false, agent: None }
    }

    /// Says something to the browser (no `session`) or a page.
    fn say(&mut self, session: &str, tab: Tab, method: &str, params: Value, then: Then) {
        self.last += 1;
        let mut line = json!({"id": self.last, "method": method, "params": params});
        if !session.is_empty() {
            line["sessionId"] = session.into();
        }
        self.asked.insert(self.last, (tab, then));
        if let Some(out) = &self.out {
            let mut line = line.to_string().into_bytes();
            line.push(0);
            let _ = out.send(line);
        }
    }

    fn begin(&mut self) {
        self.say("", 0, "Browser.getVersion", json!({}), Then::Started);
        self.say("", 0, "Target.setDiscoverTargets", json!({"discover": true}), Then::Nothing);
        self.say("", 0, "Browser.setDownloadBehavior", json!({"behavior": "deny", "eventsEnabled": true}), Then::Nothing);
        // Into the browser's own clipboard. What gets into the user's is decided in `page_says`.
        self.say("", 0, "Browser.setPermission", json!({"permission": {"name": "clipboard-write"}, "setting": "granted"}), Then::Nothing);
    }

    /// Asks a page, now or once it is there.
    fn ask(&mut self, tab: Tab, method: &'static str, params: Value, then: Then) {
        let Some(page) = self.pages.get_mut(&tab) else { return };
        if !page.is_there() {
            page.early.push((method, params, then));
        } else {
            let session = page.session.clone();
            self.say(&session, tab, method, params, then);
        }
    }

    fn tell(&mut self, tab: Tab, method: &'static str, params: Value) {
        self.ask(tab, method, params, Then::Nothing);
    }

    fn open(&mut self, tab: Tab, url: &str, view: View) {
        self.pages.insert(tab, Page { view, place: Place { url: url.into(), loading: true, ..Place::default() }, ..Page::default() });
        self.go(tab, url);
        self.say("", tab, "Target.createTarget", json!({"url": "about:blank", "newWindow": true}), Then::Made);
    }

    fn adopt(&mut self, tab: Tab, target: String, view: View) {
        // Until it is known where it is: it may have gone there before there was a line to it.
        let place = Place { url: "about:blank".into(), loading: true, ..Place::default() };
        self.pages.insert(tab, Page { view, target: target.clone(), adopted: true, place, ..Page::default() });
        self.say("", tab, "Target.attachToTarget", json!({"targetId": target, "flatten": true}), Then::Attached);
    }

    fn go(&mut self, tab: Tab, url: &str) {
        self.ask(tab, "Page.navigate", json!({"url": url}), Then::Went(url.to_owned()));
    }

    /// One page back (-1) or forward (1).
    fn step(&mut self, tab: Tab, by: isize) {
        let entry = self.pages.get(&tab).and_then(|p| p.been.get(p.now.checked_add_signed(by)?));
        if let Some(&entry) = entry {
            self.tell(tab, "Page.navigateToHistoryEntry", json!({"entryId": entry}));
        }
    }

    fn fit(&mut self, tab: Tab, view: View) {
        let Some(page) = self.pages.get_mut(&tab) else { return };
        if std::mem::replace(&mut page.view, view) != view {
            self.fit_now(tab);
        }
    }

    /// The page is laid out for its size, and drawn as large as its picture is on the screen.
    fn fit_now(&mut self, tab: Tab) {
        let Some(page) = self.pages.get(&tab) else { return };
        let (View { page, pixels, scale }, seen) = (page.view, page.shown && page.is_there());
        let size = json!({"width": page.0, "height": page.1, "deviceScaleFactor": scale, "scale": scale, "mobile": false, "dontSetVisibleSize": true});
        self.tell(tab, "Emulation.setDeviceMetricsOverride", size);
        self.tell(tab, "Emulation.setVisibleSize", json!({"width": pixels.0, "height": pixels.1}));
        // Chrome often leaves out the picture of the new size unless the pictures begin anew.
        if seen {
            self.pictures(tab, false);
            self.pictures(tab, true);
        }
    }

    fn look(&mut self, tab: Tab, look: &'static str) {
        let Some(page) = self.pages.get_mut(&tab) else { return };
        if std::mem::replace(&mut page.look, look) != look && !page.session.is_empty() {
            self.look_now(tab, look);
        }
    }

    fn look_now(&mut self, tab: Tab, look: &'static str) {
        self.tell(tab, "Emulation.setEmulatedMedia", json!({"features": [{"name": "prefers-color-scheme", "value": look}]}));
    }

    /// Pictures are only taken of pages that are looked at.
    fn show(&mut self, tab: Tab, on: bool) {
        let Some(page) = self.pages.get_mut(&tab) else { return };
        if std::mem::replace(&mut page.shown, on) != on && page.is_there() {
            self.show_now(tab, on);
        }
    }

    fn show_now(&mut self, tab: Tab, on: bool) {
        if on {
            // A page that opened this one, or the other way around, shares its window.
            self.tell(tab, "Page.bringToFront", json!({}));
        }
        self.pictures(tab, on);
    }

    fn pictures(&mut self, tab: Tab, on: bool) {
        if on {
            self.tell(tab, "Page.startScreencast", json!({"format": "png", "maxWidth": 16384, "maxHeight": 16384, "everyNthFrame": 1}));
        } else {
            self.tell(tab, "Page.stopScreencast", json!({}));
        }
    }

    fn mouse(&mut self, tab: Tab, does: Mouse, at: (f32, f32), held: Held) {
        let Some(page) = self.pages.get_mut(&tab) else { return };
        page.at = at;
        let mut event = json!({"x": at.0, "y": at.1, "modifiers": held.bits()});
        if let Some(data) = page.dragged.clone() {
            return self.drag(tab, does, event, data);
        }
        match does {
            Mouse::Moved | Mouse::Left => {
                // A page hears that the mouse left from a place outside of it.
                if does == Mouse::Left {
                    (event["x"], event["y"]) = (json!(-1), json!(-1));
                }
                event["type"] = "mouseMoved".into();
                event["buttons"] = page.down.into();
                if let Some(b) = [Button::Left, Button::Right, Button::Middle].into_iter().find(|b| page.down & b.bit() != 0) {
                    event["button"] = b.name().into();
                }
                if page.moving {
                    page.move_to = Some(event);
                } else {
                    page.moving = true;
                    self.ask(tab, "Input.dispatchMouseEvent", event, Then::Moved);
                }
            }
            Mouse::Pressed(button, clicks) | Mouse::Released(button, clicks) => {
                let pressed = matches!(does, Mouse::Pressed(..));
                if pressed { page.down |= button.bit() } else { page.down &= !button.bit() }
                page.pressed = Some(Instant::now()).filter(|_| pressed).or(page.pressed);
                // A move that waits comes before it.
                let waiting = page.move_to.take();
                event["type"] = if pressed { "mousePressed" } else { "mouseReleased" }.into();
                event["button"] = button.name().into();
                event["buttons"] = page.down.into();
                event["clickCount"] = clicks.into();
                if let Some(waiting) = waiting {
                    self.tell(tab, "Input.dispatchMouseEvent", waiting);
                }
                self.tell(tab, "Input.dispatchMouseEvent", event);
            }
            Mouse::Rolled(x, y) => {
                event["type"] = "mouseWheel".into();
                if page.rolling {
                    let (_, dx, dy) = page.roll_by.take().unwrap_or((Value::Null, 0.0, 0.0));
                    page.roll_by = Some((event, dx + x, dy + y));
                } else {
                    page.rolling = true;
                    (event["deltaX"], event["deltaY"]) = (json!(x), json!(y));
                    self.ask(tab, "Input.dispatchMouseEvent", event, Then::Rolled);
                }
            }
        }
    }

    /// The mouse while something of the page hangs on it.
    fn drag(&mut self, tab: Tab, does: Mouse, mut event: Value, data: Value) {
        let Some(page) = self.pages.get_mut(&tab) else { return };
        event["data"] = data;
        event["type"] = match does {
            Mouse::Moved => "dragOver",
            Mouse::Left => "dragCancel",
            Mouse::Released(..) => "drop",
            _ => return,
        }
        .into();
        if let Mouse::Released(button, clicks) = does {
            page.dragged = None;
            page.down &= !button.bit();
            let up = json!({"type": "mouseReleased", "x": event["x"], "y": event["y"], "button": button.name(), "buttons": page.down, "clickCount": clicks, "modifiers": event["modifiers"]});
            self.tell(tab, "Input.dispatchDragEvent", event);
            self.tell(tab, "Input.dispatchMouseEvent", up);
        } else {
            self.tell(tab, "Input.dispatchDragEvent", event);
        }
    }

    fn key(&mut self, tab: Tab, key: Key) {
        if let Some(page) = self.pages.get_mut(&tab).filter(|_| key.down) {
            page.pressed = Some(Instant::now());
        }
        // A key that types something is a "keyDown", one that does not a "rawKeyDown".
        let kind = match (key.down, &key.text) {
            (true, Some(_)) => "keyDown",
            (true, None) => "rawKeyDown",
            (false, _) => "keyUp",
        };
        let mut event = json!({
            "type": kind, "key": key.key, "code": key.code, "modifiers": key.held.bits(), "autoRepeat": key.again, "isKeypad": key.keypad,
            "windowsVirtualKeyCode": key.number, "nativeVirtualKeyCode": key.number,
        });
        if cfg!(target_os = "macos")
            && let Some(command) = mac_command(&key)
        {
            event["commands"] = json!([command]);
        }
        if let Some(text) = key.text.filter(|_| key.down) {
            event["text"] = text.into();
        }
        self.tell(tab, "Input.dispatchKeyEvent", event);
    }

    /// A line of the browser: what it means for the window.
    fn hear(&mut self, mut m: Value) -> Vec<(Tab, News)> {
        if let Some(id) = m["id"].as_u64() {
            return match self.asked.remove(&id) {
                Some((tab, then)) => self.answered(tab, then, &m),
                None => Vec::new(),
            };
        }
        let method = m["method"].as_str().unwrap_or_default().to_owned();
        let session = m["sessionId"].as_str().unwrap_or_default().to_owned();
        let p = m["params"].take();
        if session.is_empty() {
            return self.browser_says(&method, &p);
        }
        match self.pages.iter().find(|(_, page)| page.session == session).map(|(&tab, _)| tab) {
            Some(tab) => self.page_says(tab, &method, &p),
            None => Vec::new(),
        }
    }

    fn tab_of(&self, target: &Value) -> Option<Tab> {
        let target = target.as_str().filter(|t| !t.is_empty())?;
        self.pages.iter().find(|(_, page)| page.target == target).map(|(&tab, _)| tab)
    }

    fn browser_says(&mut self, method: &str, p: &Value) -> Vec<(Tab, News)> {
        let info = &p["targetInfo"];
        match method {
            "Target.targetCreated" if info["type"] == "page" && self.tab_of(&info["targetId"]).is_none() => match self.tab_of(&info["openerId"]) {
                Some(tab) => vec![(tab, News::Opened { target: info["targetId"].as_str().unwrap_or_default().to_owned() })],
                None => Vec::new(),
            },
            "Target.targetDestroyed" => match self.tab_of(&p["targetId"]) {
                Some(tab) => {
                    self.pages.remove(&tab);
                    vec![(tab, News::Closed)]
                }
                None => Vec::new(),
            },
            "Target.targetCrashed" => {
                let Some(tab) = self.tab_of(&p["targetId"]) else { return Vec::new() };
                self.failed(tab, "ERR_PAGE_CRASHED")
            }
            "Browser.downloadWillBegin" => {
                let tab = self.tab_of(&p["frameId"]).or_else(|| self.pages.iter().find(|(_, page)| page.shown).map(|(&tab, _)| tab));
                tab.map(|tab| (tab, News::Download(p["suggestedFilename"].as_str().unwrap_or_default().to_owned()))).into_iter().collect()
            }
            _ => Vec::new(),
        }
    }

    fn page_says(&mut self, tab: Tab, method: &str, p: &Value) -> Vec<(Tab, News)> {
        let Some(page) = self.pages.get_mut(&tab) else { return Vec::new() };
        let main = p["frameId"].as_str() == Some(&page.target);
        match method {
            "Page.screencastFrame" => {
                let session = page.session.clone();
                self.seen.push((session, p["sessionId"].as_i64().unwrap_or_default()));
                p["data"].as_str().and_then(unbase64).map(|png| (tab, News::Picture(png))).into_iter().collect()
            }
            // The empty page a tab begins with is there at once. It is not the one that was asked for.
            "Page.frameStartedLoading" | "Page.frameStoppedLoading" if main && page.is_there() => {
                page.place.loading = method == "Page.frameStartedLoading";
                self.placed(tab)
            }
            "Page.frameNavigated" if p["frame"]["id"].as_str() == Some(&page.target) => self.arrived(tab, &p["frame"]),
            "Page.navigatedWithinDocument" if main => {
                page.place.url = p["url"].as_str().unwrap_or_default().to_owned();
                self.look_back(tab);
                self.placed(tab)
            }
            "Page.domContentEventFired" => {
                self.look_back(tab);
                Vec::new()
            }
            "Page.loadEventFired" if page.place.failed.is_none() => {
                self.icon(tab);
                Vec::new()
            }
            "Page.javascriptDialogOpening" => {
                // It runs, then, and hears nothing else before this was answered.
                self.ready(tab);
                let kind = match p["type"].as_str() {
                    Some("confirm") => Asks::Yes,
                    Some("prompt") => Asks::Text,
                    Some("beforeunload") => Asks::Leave,
                    _ => Asks::Seen,
                };
                let words = |v: &Value| v.as_str().unwrap_or_default().to_owned();
                vec![(tab, News::Asks(Question { kind, words: words(&p["message"]), first: words(&p["defaultPrompt"]) }))]
            }
            "Page.javascriptDialogClosed" => vec![(tab, News::Settled)],
            "Page.fileChooserOpened" => {
                page.wants = p["backendNodeId"].as_i64();
                vec![(tab, News::Files { many: p["mode"] == "selectMultiple" })]
            }
            "Input.dragIntercepted" => {
                page.dragged = Some(p["data"].clone());
                let event = json!({"type": "dragEnter", "x": page.at.0, "y": page.at.1, "data": p["data"]});
                self.tell(tab, "Input.dispatchDragEvent", event);
                Vec::new()
            }
            // Only what the user pressed something for: a page may not fill the clipboard by itself.
            "Runtime.bindingCalled" if p["name"] == "polarisCopies" => {
                let words = p["payload"].as_str().filter(|words| !words.is_empty() && page.pressed.is_some_and(|at| at.elapsed() < PRESSED));
                words.map(|words| (tab, News::Copied(words.to_owned()))).into_iter().collect()
            }
            "Runtime.bindingCalled" if p["name"] == "polarisTells" => {
                let said: Value = p["payload"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
                if let Some(look) = said["pointer"].as_str() {
                    return vec![(tab, News::Pointer(look.to_owned()))];
                }
                if let Some(title) = said["title"].as_str() {
                    if page.place.failed.is_none() {
                        page.place.title = title.to_owned();
                    }
                    return self.placed(tab);
                }
                page.listing = p["executionContextId"].as_i64();
                list_of(&said["list"], page.at, page.view.scale).map(|list| (tab, News::List(list))).into_iter().collect()
            }
            _ => Vec::new(),
        }
    }

    fn answered(&mut self, tab: Tab, then: Then, m: &Value) -> Vec<(Tab, News)> {
        let r = &m["result"];
        let value = &r["result"]["value"];
        let failure = m["error"]["message"].as_str();
        match then {
            Then::Nothing => Vec::new(),
            Then::Started => {
                self.started = true;
                self.agent = agent(r["userAgent"].as_str().unwrap_or_default(), r["product"].as_str().unwrap_or_default());
                Vec::new()
            }
            Then::Made => match r["targetId"].as_str() {
                Some(target) => {
                    let target = target.to_owned();
                    match self.pages.get_mut(&tab) {
                        Some(page) => {
                            page.target = target.clone();
                            self.say("", tab, "Target.attachToTarget", json!({"targetId": target, "flatten": true}), Then::Attached);
                        }
                        // It was closed again before it was there.
                        None => self.say("", 0, "Target.closeTarget", json!({"targetId": target}), Then::Nothing),
                    }
                    Vec::new()
                }
                None => self.failed(tab, failure.unwrap_or("ERR_FAILED")),
            },
            Then::Attached => match r["sessionId"].as_str() {
                Some(session) => {
                    self.attached(tab, session.to_owned());
                    Vec::new()
                }
                None => self.failed(tab, failure.unwrap_or("ERR_FAILED")),
            },
            Then::Went(url) => {
                let why = r["errorText"].as_str().map(|e| e.trim_start_matches("net::")).or(failure.map(|_| "ERR_INVALID_URL"));
                // Another address was gone to meanwhile.
                let on = self.asked.values().any(|(other, then)| *other == tab && matches!(then, Then::Went(_)));
                let Some(page) = self.pages.get_mut(&tab).filter(|_| !on) else { return Vec::new() };
                match why {
                    None => Vec::new(),
                    // It was a file to save: the page is still the one before.
                    Some("ERR_ABORTED") => {
                        (page.told, page.place.loading) = (Place::default(), false);
                        self.placed(tab)
                    }
                    Some(why) => {
                        page.place.url = url;
                        self.failed(tab, why)
                    }
                }
            }
            Then::History(again) if failure.is_some() => {
                if again > 0 {
                    self.ask(tab, "Page.getNavigationHistory", json!({}), Then::History(again - 1));
                }
                Vec::new()
            }
            Then::History(_) => {
                let Some(page) = self.pages.get_mut(&tab) else { return Vec::new() };
                let entries = r["entries"].as_array().map(Vec::as_slice).unwrap_or_default();
                // A tab begins with an empty page nobody went to.
                let own: Vec<&Value> = entries.iter().skip_while(|e| e["url"] == "about:blank").collect();
                let now = r["currentIndex"].as_u64().unwrap_or_default() as usize;
                page.now = now.saturating_sub(entries.len() - own.len());
                page.been = own.iter().filter_map(|e| e["id"].as_i64()).collect();
                (page.place.back, page.place.forward) = (page.now > 0, page.now + 1 < page.been.len());
                // Right after a change of pages this can still be the one before.
                let same = |e: &&&Value| e["url"].as_str().is_some_and(|url| url.split('#').next() == page.place.url.split('#').next());
                if let Some(title) = own.get(page.now).filter(same).and_then(|e| e["title"].as_str()).filter(|t| !t.is_empty())
                    && page.place.failed.is_none()
                {
                    page.place.title = title_of(title, &page.place.url);
                }
                self.placed(tab)
            }
            Then::Ready => {
                self.ready(tab);
                Vec::new()
            }
            Then::Tree => {
                // Else it was heard of meanwhile.
                let Some(page) = self.pages.get_mut(&tab).filter(|page| page.place.url == "about:blank") else { return Vec::new() };
                page.place.loading = false;
                let news = self.arrived(tab, &r["frameTree"]["frame"]);
                self.icon(tab);
                if news.is_empty() { self.placed(tab) } else { news }
            }
            Then::Reason => {
                self.look_back(tab);
                self.failed(tab, value.as_str().filter(|v| !v.is_empty()).unwrap_or("ERR_FAILED"))
            }
            Then::Moved => {
                let next = self.pages.get_mut(&tab).and_then(|page| {
                    let next = page.move_to.take();
                    page.moving = next.is_some();
                    next
                });
                if let Some(next) = next {
                    self.ask(tab, "Input.dispatchMouseEvent", next, Then::Moved);
                }
                Vec::new()
            }
            Then::Rolled => {
                let next = self.pages.get_mut(&tab).and_then(|page| {
                    let next = page.roll_by.take();
                    page.rolling = next.is_some();
                    next
                });
                if let Some((mut event, x, y)) = next {
                    (event["deltaX"], event["deltaY"]) = (json!(x), json!(y));
                    self.ask(tab, "Input.dispatchMouseEvent", event, Then::Rolled);
                }
                Vec::new()
            }
            Then::Icon => value.as_str().and_then(|v| v.strip_prefix("data:image/png;base64,")).and_then(unbase64).map(|png| (tab, News::Icon(png))).into_iter().collect(),
            Then::Pasted(text) => {
                // The page did not take it itself.
                if value != false {
                    self.tell(tab, "Input.insertText", json!({"text": text}));
                }
                Vec::new()
            }
            Then::Shot => r["data"].as_str().and_then(unbase64).map(|png| (tab, News::Shot(png))).into_iter().collect(),
        }
    }

    /// The page is at this place now, or the browser shows its own page for one that is not there.
    fn arrived(&mut self, tab: Tab, frame: &Value) -> Vec<(Tab, News)> {
        let url = frame["url"].as_str().unwrap_or_default();
        let Some(page) = self.pages.get_mut(&tab).filter(|_| !matches!(url, "" | "about:blank")) else { return Vec::new() };
        page.place.title.clear();
        page.listing = None;
        if let Some(sought) = frame["unreachableUrl"].as_str() {
            page.place.url = sought.to_owned();
            // What it is called is on the page the browser shows instead.
            self.ask(tab, "Runtime.evaluate", json!({"expression": REASON, "returnByValue": true}), Then::Reason);
            return Vec::new();
        }
        page.place.url = format!("{url}{}", frame["urlFragment"].as_str().unwrap_or_default());
        page.place.failed = None;
        self.look_back(tab);
        self.placed(tab)
    }

    /// There is a line to the page: how it is to be.
    fn attached(&mut self, tab: Tab, session: String) {
        let Some(page) = self.pages.get_mut(&tab) else { return self.say(&session, 0, "Page.close", json!({}), Then::Nothing) };
        page.session = session;
        let (early, look) = (std::mem::take(&mut page.early), page.look);
        self.tell(tab, "Page.enable", json!({}));
        self.tell(tab, "Runtime.enable", json!({}));
        for name in ["polarisTells", "polarisCopies"] {
            self.tell(tab, "Runtime.addBinding", json!({"name": name, "executionContextName": "polaris"}));
        }
        self.tell(tab, "Page.addScriptToEvaluateOnNewDocument", json!({"source": SCRIPT, "worldName": "polaris", "runImmediately": true}));
        self.tell(tab, "Page.addScriptToEvaluateOnNewDocument", json!({"source": COPIES, "runImmediately": true}));
        self.tell(tab, "Page.setInterceptFileChooserDialog", json!({"enabled": true}));
        self.tell(tab, "Input.setInterceptDrags", json!({"enabled": true}));
        self.tell(tab, "Emulation.setFocusEmulationEnabled", json!({"enabled": true}));
        if let Some(agent) = self.agent.clone() {
            self.tell(tab, "Emulation.setUserAgentOverride", agent);
        }
        if !look.is_empty() {
            self.look_now(tab, look);
        }
        self.fit_now(tab);
        // Chrome's process for a page can crash when the page goes somewhere before it heard all this.
        self.ask(tab, "Runtime.evaluate", json!({"expression": "0"}), Then::Ready);
        if let Some(page) = self.pages.get_mut(&tab) {
            (page.waits, page.early) = (true, early);
        }
    }

    /// The page heard how it is to be. Now what waited.
    fn ready(&mut self, tab: Tab) {
        let Some(page) = self.pages.get_mut(&tab) else { return };
        if !std::mem::take(&mut page.waits) {
            return;
        }
        let (early, shown, adopted) = (std::mem::take(&mut page.early), page.shown, page.adopted);
        for (method, params, then) in early {
            self.ask(tab, method, params, then);
        }
        if shown {
            self.show_now(tab, true);
        }
        if adopted {
            self.ask(tab, "Page.getFrameTree", json!({}), Then::Tree);
        }
    }

    fn icon(&mut self, tab: Tab) {
        self.ask(tab, "Runtime.evaluate", json!({"expression": ICON, "awaitPromise": true, "returnByValue": true}), Then::Icon);
    }

    fn look_back(&mut self, tab: Tab) {
        self.ask(tab, "Page.getNavigationHistory", json!({}), Then::History(5));
    }

    fn failed(&mut self, tab: Tab, why: &str) -> Vec<(Tab, News)> {
        let Some(page) = self.pages.get_mut(&tab) else { return Vec::new() };
        page.place.failed = Some(why.to_owned());
        page.place.loading = false;
        page.place.title.clear();
        self.placed(tab)
    }

    /// The tab's place, if it is another one now.
    fn placed(&mut self, tab: Tab) -> Vec<(Tab, News)> {
        match self.pages.get_mut(&tab) {
            Some(page) if page.told != page.place => {
                page.told = page.place.clone();
                vec![(tab, News::Place(page.place.clone()))]
            }
            _ => Vec::new(),
        }
    }

    /// Lets the browser take the next pictures.
    fn next_pictures(&mut self) {
        for (session, number) in std::mem::take(&mut self.seen) {
            self.say(&session, 0, "Page.screencastFrameAck", json!({"sessionId": number}), Then::Nothing);
        }
    }
}

/// A page without a title gets its address for one, which is shown anyway.
fn title_of(title: &str, url: &str) -> String {
    if url.split_once("://").is_some_and(|(_, rest)| rest.trim_end_matches('/') == title.trim_end_matches('/')) || url == title { String::new() } else { title.to_owned() }
}

/// What a key does in a text on a Mac: there the system says so, and the key alone does nothing.
fn mac_command(key: &Key) -> Option<&'static str> {
    let Held { alt: false, ctrl: false, meta: true, shift } = key.held else { return None };
    Some(match (key.key.as_str(), shift) {
        _ if !key.down => return None,
        ("a", false) => "selectAll",
        ("c", false) => "copy",
        ("x", false) => "cut",
        ("z", false) => "undo",
        ("z" | "Z", true) => "redo",
        ("Backspace", _) => "deleteToBeginningOfLine",
        ("ArrowLeft", false) => "moveToLeftEndOfLine",
        ("ArrowRight", false) => "moveToRightEndOfLine",
        ("ArrowUp", false) => "moveToBeginningOfDocument",
        ("ArrowDown", false) => "moveToEndOfDocument",
        ("ArrowLeft", true) => "moveToLeftEndOfLineAndModifySelection",
        ("ArrowRight", true) => "moveToRightEndOfLineAndModifySelection",
        ("ArrowUp", true) => "moveToBeginningOfDocumentAndModifySelection",
        ("ArrowDown", true) => "moveToEndOfDocumentAndModifySelection",
        _ => return None,
    })
}

fn list_of(said: &Value, pressed: (f32, f32), scale: f32) -> Option<List> {
    let number = |v: &Value| v.as_f64().unwrap_or_default() as f32;
    let mut at = [number(&said["x"]), number(&said["y"]), number(&said["w"]), number(&said["h"])];
    // In a frame of the page the field only knows its place there, but it was pressed.
    if let (Some(dx), Some(dy)) = (said["dx"].as_f64(), said["dy"].as_f64()) {
        (at[0], at[1]) = (pressed.0 / scale - dx as f32, pressed.1 / scale - dy as f32);
    }
    let choices = said["choices"].as_array()?.iter().map(|c| Choice {
        number: c["n"].as_u64().unwrap_or_default() as usize,
        words: c["words"].as_str().unwrap_or_default().to_owned(),
        group: c["group"].as_str().unwrap_or_default().to_owned(),
        off: c["off"] == true,
    });
    Some(List { at, choices: choices.collect(), chosen: said["now"].as_u64().unwrap_or(u64::MAX) as usize })
}

/// What a browser without a window is to call itself: sites that look at the name take
/// "HeadlessChrome" for a robot, but a person uses this one. `None`: it has another name.
fn agent(own: &str, product: &str) -> Option<Value> {
    let name = own.contains("HeadlessChrome").then(|| own.replace("HeadlessChrome", "Chrome"))?;
    let version = product.split_once('/').map_or("", |(_, version)| version);
    let brands = |version: &str| json!([{"brand": "Chromium", "version": version}, {"brand": "Not)A;Brand", "version": "99"}]);
    let system = if cfg!(target_os = "macos") { "macOS" } else if cfg!(windows) { "Windows" } else { "Linux" };
    let more = json!({
        "brands": brands(version.split('.').next().unwrap_or_default()), "fullVersionList": brands(version), "platform": system,
        "platformVersion": "", "architecture": "", "model": "", "mobile": false,
    });
    Some(json!({"userAgent": name, "userAgentMetadata": more}))
}

/// The browser's own page for an address it cannot show has the reason on it.
const REASON: &str = "(window.loadTimeDataRaw&&loadTimeDataRaw.errorCode)||(document.querySelector('.error-code')||{}).textContent||''";

/// The site's sign, drawn anew as a small PNG: it can be of any kind of picture.
const ICON: &str = r#"(async()=>{const l=[...document.querySelectorAll('link[rel~="icon"]')].pop();const i=new Image();
i.src=l?l.href:new URL('/favicon.ico',location.href).href;await i.decode();
const c=document.createElement('canvas');c.width=c.height=64;c.getContext('2d').drawImage(i,0,0,64,64);return c.toDataURL('image/png')})()"#;

/// Runs in each page: what its scripts copy goes to [`SCRIPT`] too, which tells it.
const COPIES: &str = r#"(()=>{const c=globalThis.Clipboard&&Clipboard.prototype;if(!c||!c.writeText)return;
const tell=t=>document.dispatchEvent(new CustomEvent('polaris-copies',{detail:String(t)})),text=c.writeText,items=c.write;
c.writeText=function(t){tell(t);return text.apply(this,arguments)};
c.write=function(all){try{for(const i of all)if(i.types.includes('text/plain'))i.getType('text/plain').then(b=>b.text()).then(tell)}catch{}return items.apply(this,arguments)}})()"#;

/// Runs beside each page, where the page cannot see it: tells its title, how the pointer looks
/// there, which `<select>` was pressed, and what is copied. Browsers do not copy passwords.
const SCRIPT: &str = r#"(()=>{
const tell=w=>polarisTells(JSON.stringify(w));
let last='',title='',open=null;
const name=()=>{if(document.title!==title){title=document.title;tell({title})}};
if(top===self)addEventListener('DOMContentLoaded',()=>{name();if(document.head)new MutationObserver(name).observe(document.head,{childList:true,subtree:true,characterData:true})});
const typed=e=>e instanceof HTMLTextAreaElement||e.isContentEditable||e instanceof HTMLInputElement&&!/^(button|submit|reset|checkbox|radio|range|file|color|image)$/.test(e.type);
const words=(x,y)=>{const c=document.caretRangeFromPoint(x,y),n=c&&c.startContainer;if(!n||n.nodeType!==3||getComputedStyle(n.parentElement).userSelect==='none')return false;
const r=document.createRange(),o=c.startOffset;r.setStart(n,Math.max(0,o-1));r.setEnd(n,Math.min(n.length,o+1));
return [...r.getClientRects()].some(b=>x>=b.left-1&&x<=b.right+1&&y>=b.top&&y<=b.bottom)};
addEventListener('mousemove',e=>{const el=e.composedPath()[0];if(!(el instanceof Element))return;let c=getComputedStyle(el).cursor;
if(c==='auto')c=typed(el)||words(e.clientX,e.clientY)?'text':'default';if(c!==last){last=c;tell({pointer:c})}},{capture:true,passive:true});
const list=(s,e)=>{open=s;const b=s.getBoundingClientRect();tell({list:{x:b.left,y:b.top,w:b.width,h:b.height,dx:e&&e.clientX-b.left,dy:e&&e.clientY-b.top,now:s.selectedIndex,
choices:[...s.options].slice(0,5000).flatMap((o,n)=>{const g=o.parentElement instanceof HTMLOptGroupElement?o.parentElement:null;
return o.hidden?[]:[{n,words:o.label,group:g?g.label:'',off:o.disabled||!!g&&g.disabled}]})}})};
const field=e=>{const el=e.composedPath()[0],s=el instanceof Element&&el.closest('select');return s&&!s.multiple&&s.size<2&&!s.disabled?s:null};
const chosen=e=>/^(TEXTAREA|INPUT)$/.test(e.tagName)&&typeof e.selectionStart==='number'?e.type==='password'?'':e.value.slice(e.selectionStart,e.selectionEnd):String(getSelection());
for(const k of ['copy','cut'])addEventListener(k,e=>{if(e.isTrusted)polarisCopies(e.defaultPrevented?e.clipboardData.getData('text/plain'):chosen(e.composedPath()[0]))});
document.addEventListener('polaris-copies',e=>polarisCopies(String(e.detail)));
addEventListener('mousedown',e=>{const s=e.button===0&&field(e);if(s){e.preventDefault();s.focus();list(s,e)}},true);
addEventListener('keydown',e=>{const s=field(e);if(s&&(e.key===' '||e.key==='Enter'||e.key==='F4'||e.altKey&&/^Arrow(Up|Down)$/.test(e.key))){e.preventDefault();list(s)}},true);
globalThis.polarisPick=n=>{const s=open;open=null;if(!s||n<0||s.selectedIndex===n)return;s.selectedIndex=n;for(const t of ['input','change'])s.dispatchEvent(new Event(t,{bubbles:true}))};
})()"#;

/// The address somebody means with what they typed.
pub fn address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() || typed.contains(char::is_whitespace) {
        return None;
    }
    if let Some((scheme, rest)) = typed.split_once("://") {
        let web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
        return (web && !rest.is_empty()).then(|| typed.to_owned());
    }
    // A port alone is one of this computer.
    if typed.trim_start_matches(':').parse::<u16>().is_ok() {
        return Some(format!("http://localhost:{}", typed.trim_start_matches(':')));
    }
    let host = typed.split(['/', '?', '#']).next().unwrap_or_default();
    let name = if host.starts_with('[') { host.split_inclusive(']').next().unwrap_or(host) } else { host.split(':').next().unwrap_or(host) };
    let here = ["localhost", "127.0.0.1", "0.0.0.0", "[::1]", "[::]"].iter().any(|h| name.eq_ignore_ascii_case(h)) || name.to_ascii_lowercase().ends_with(".localhost");
    (!name.is_empty()).then(|| format!("{}://{typed}", if here { "http" } else { "https" }))
}

/// The two parts of a web address without the sign-in that can be between them: its scheme, and the
/// site with what follows.
fn parts(url: &str) -> Option<(&str, &str)> {
    let at = url.find("://")? + 3;
    let (scheme, rest) = url.split_at(at);
    let web = scheme.eq_ignore_ascii_case("http://") || scheme.eq_ignore_ascii_case("https://");
    let site = rest.split(['/', '?', '#']).next().unwrap_or_default();
    web.then(|| (scheme, &rest[site.rfind('@').map_or(0, |at| at + 1)..]))
}

/// The site of an address, with its port. Empty: it is none of the web.
pub fn host(url: &str) -> &str {
    parts(url).and_then(|(_, rest)| rest.split(['/', '?', '#']).next()).unwrap_or_default()
}

/// An address in short, without what says nothing: `localhost:3000/a`.
pub fn label(url: &str) -> &str {
    let Some((_, rest)) = parts(url) else { return url };
    rest.strip_suffix('/').filter(|site| !site.contains(['/', '?', '#'])).unwrap_or(rest)
}

/// A page that a project had open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visit {
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// When that was, in seconds.
    pub at: u64,
}

/// Puts a page on top of a list of them. Each is there once, and never with a password in it.
pub fn remember(visits: &mut Vec<Visit>, url: &str, title: &str, at: u64) {
    let Some((scheme, rest)) = parts(url) else { return };
    let url = format!("{scheme}{rest}");
    let before = visits.iter().position(|v| v.url == url).map(|n| visits.remove(n));
    let title = if title.is_empty() { before.map(|v| v.title).unwrap_or_default() } else { title.chars().take(TITLE).collect() };
    visits.insert(0, Visit { url, title, at });
    visits.truncate(VISITS);
}

/// The browser pages are shown with: the first one that is installed, or `POLARIS_BROWSER`.
pub fn find() -> Option<PathBuf> {
    match std::env::var_os("POLARIS_BROWSER").filter(|p| !p.is_empty()) {
        Some(own) => Some(PathBuf::from(own)).filter(|p| p.is_file()),
        None => installed().into_iter().find(|p| p.is_file()),
    }
}

/// Where such browsers are.
fn installed() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        let names = ["Google Chrome", "Microsoft Edge", "Brave Browser", "Chromium", "Vivaldi"];
        let inside = |dir: PathBuf| names.map(|n| dir.join(format!("{n}.app/Contents/MacOS/{n}")));
        [PathBuf::from("/Applications"), crate::platform::home().join("Applications")].into_iter().flat_map(inside).collect()
    } else if cfg!(windows) {
        let programs = [r"Google\Chrome\Application\chrome.exe", r"Microsoft\Edge\Application\msedge.exe", r"BraveSoftware\Brave-Browser\Application\brave.exe", r"Chromium\Application\chrome.exe", r"Vivaldi\Application\vivaldi.exe"];
        let dirs: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
        programs.iter().flat_map(|p| dirs.iter().map(move |d| d.join(p))).collect()
    } else {
        let names = ["google-chrome-stable", "google-chrome", "chromium", "chromium-browser", "microsoft-edge-stable", "microsoft-edge", "brave-browser", "brave", "vivaldi-stable", "vivaldi"];
        let path = std::env::var_os("PATH").unwrap_or_default();
        let dirs: Vec<PathBuf> = std::env::split_paths(&path).filter(|d| d.is_absolute()).collect();
        names.iter().flat_map(|n| dirs.iter().map(move |d| d.join(n))).filter(|p| !is_snap(p)).collect()
    }
}

/// Whether this program is in a snap, as Ubuntu's Chromium is, or a script that starts it. It may
/// write into no hidden folder of the user's, which Polaris's is.
fn is_snap(program: &Path) -> bool {
    let Ok(real) = program.canonicalize() else { return false };
    let small = std::fs::metadata(&real).is_ok_and(|m| m.len() < 1 << 14);
    real.file_name().is_some_and(|name| name == "snap") || small && std::fs::read(&real).is_ok_and(|s| String::from_utf8_lossy(&s).contains("/snap/bin/"))
}

/// How the browser is started. It is a plain one: nothing is fetched for its own sake, and it asks
/// neither for a keyring nor to be the default.
fn arguments(profile: &Path) -> Vec<OsString> {
    let mut to: OsString = "--user-data-dir=".into();
    to.push(profile);
    let fixed = [
        "--headless=new", "--no-startup-window", "--no-first-run", "--no-default-browser-check", "--disable-background-networking", "--disable-component-update",
        "--disable-default-apps", "--disable-extensions", "--disable-sync", "--disable-features=Translate,MediaRouter,OptimizationHints", "--password-store=basic",
        "--use-mock-keychain", "--force-color-profile=srgb",
    ];
    fixed.iter().map(OsString::from).chain([to]).collect()
}

/// A running browser. It ends when this goes.
pub struct Browser {
    talk: Arc<Mutex<Talk>>,
    /// Goes with the browser, which tells the one that waits for its end; and that one.
    over: Option<(Sender<()>, JoinHandle<()>)>,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Browser")
    }
}

impl Browser {
    /// Starts `program` and waits until it answers.
    pub fn start(program: &Path, profile: &Path, tell: impl Fn(Tab, News) + Send + Sync + 'static) -> std::io::Result<Browser> {
        std::fs::create_dir_all(profile)?;
        let (hears, to) = std::io::pipe()?;
        let (from, says) = std::io::pipe()?;
        let mut c = crate::platform::cmd(program);
        c.args(arguments(profile)).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        crate::platform::browser_pipes(&mut c, &hears, &says)?;
        let mut child = c.spawn()?;
        drop((c, hears, says));
        let tell: Arc<dyn Fn(Tab, News) + Send + Sync> = Arc::new(tell);
        let (over, wait) = mpsc::channel();
        let (up, started) = mpsc::channel();
        let ended = tell.clone();
        let waits = std::thread::spawn(move || {
            // The pipe's end would not do: another program that was started at the same moment can hold it.
            let mut patience = None;
            loop {
                match wait.recv_timeout(Duration::from_millis(250)) {
                    Err(RecvTimeoutError::Disconnected) if patience.is_none() => patience = Some(Instant::now() + END),
                    Err(RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(100)),
                    _ => {}
                }
                if patience.is_some_and(|p| Instant::now() > p) {
                    let _ = child.kill();
                }
                if !matches!(child.try_wait(), Ok(None)) {
                    break;
                }
            }
            ended(0, News::Ended);
        });
        let mut browser = Browser::over(from, to, tell, up);
        browser.over = Some((over, waits));
        match started.recv_timeout(START) {
            Ok(()) => Ok(browser),
            Err(_) => Err(Error::other("the browser did not start")),
        }
    }

    /// The talk with whatever is at the other end of two pipes.
    fn over(from: impl Read + Send + 'static, mut to: impl Write + Send + 'static, tell: Arc<dyn Fn(Tab, News) + Send + Sync>, up: Sender<()>) -> Browser {
        let (out, lines) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            // Its end closes the pipe, which ends a browser that did not hear or listen.
            while let Ok(line) = lines.recv() {
                if to.write_all(&line).and_then(|()| to.flush()).is_err() {
                    break;
                }
            }
        });
        let talk = Arc::new(Mutex::new(Talk::new(out)));
        talk.lock().unwrap().begin();
        let hearing = talk.clone();
        std::thread::spawn(move || {
            let mut from = BufReader::with_capacity(1 << 16, from);
            let mut up = Some(up);
            let mut line = Vec::new();
            while from.read_until(0, &mut line).is_ok_and(|n| n > 0) {
                line.pop();
                if let Ok(said) = serde_json::from_slice(&line) {
                    let (news, started) = {
                        let mut talk = hearing.lock().unwrap();
                        (talk.hear(said), talk.started)
                    };
                    if started && let Some(up) = up.take() {
                        let _ = up.send(());
                    }
                    for (tab, news) in news {
                        tell(tab, news);
                    }
                    hearing.lock().unwrap().next_pictures();
                }
                line.clear();
            }
        });
        Browser { talk, over: None }
    }

    /// Ends it and waits until it is gone, for a few seconds at the most.
    pub fn end(mut self) {
        let over = self.over.take();
        drop(self);
        if let Some((over, waits)) = over {
            drop(over);
            let _ = waits.join();
        }
    }

    fn with<T>(&self, what: impl FnOnce(&mut Talk) -> T) -> T {
        what(&mut self.talk.lock().unwrap())
    }

    pub fn open(&self, tab: Tab, url: &str, view: View) {
        self.with(|t| t.open(tab, url, view));
    }

    /// Makes a tab of a page that another one opened.
    pub fn adopt(&self, tab: Tab, target: String, view: View) {
        self.with(|t| t.adopt(tab, target, view));
    }

    pub fn close(&self, tab: Tab) {
        self.with(|t| {
            if let Some(page) = t.pages.remove(&tab)
                && !page.target.is_empty()
            {
                t.say("", 0, "Target.closeTarget", json!({"targetId": page.target}), Then::Nothing);
            }
        });
    }

    pub fn go(&self, tab: Tab, url: &str) {
        self.with(|t| t.go(tab, url));
    }

    pub fn back(&self, tab: Tab) {
        self.with(|t| t.step(tab, -1));
    }

    pub fn forward(&self, tab: Tab) {
        self.with(|t| t.step(tab, 1));
    }

    /// Loads the page again, `anew`: without what was kept of it.
    pub fn reload(&self, tab: Tab, anew: bool) {
        self.with(|t| t.tell(tab, "Page.reload", json!({"ignoreCache": anew})));
    }

    pub fn stop(&self, tab: Tab) {
        self.with(|t| t.tell(tab, "Page.stopLoading", json!({})));
    }

    pub fn fit(&self, tab: Tab, view: View) {
        self.with(|t| t.fit(tab, view));
    }

    /// Whether the page is looked at.
    pub fn show(&self, tab: Tab, on: bool) {
        self.with(|t| t.show(tab, on));
    }

    pub fn look(&self, tab: Tab, look: Look) {
        let value = match look {
            Look::System => "",
            Look::Light => "light",
            Look::Dark => "dark",
        };
        self.with(|t| t.look(tab, value));
    }

    /// The mouse, at a place in the picture.
    pub fn mouse(&self, tab: Tab, does: Mouse, at: (f32, f32), held: Held) {
        self.with(|t| t.mouse(tab, does, at, held));
    }

    pub fn key(&self, tab: Tab, key: Key) {
        self.with(|t| t.key(tab, key));
    }

    /// Text that came in one piece, as from an input method.
    pub fn write(&self, tab: Tab, text: &str) {
        self.with(|t| t.tell(tab, "Input.insertText", json!({"text": text})));
    }

    /// Text that an input method has not decided on yet, with the selection in it (in characters).
    pub fn compose(&self, tab: Tab, text: &str, selected: (usize, usize)) {
        self.with(|t| t.tell(tab, "Input.imeSetComposition", json!({"text": text, "selectionStart": selected.0, "selectionEnd": selected.1})));
    }

    /// Text from the clipboard. Pages that do something of their own with it get to.
    pub fn paste(&self, tab: Tab, text: String) {
        let takes = format!(
            "(()=>{{const d=new DataTransfer();d.setData('text/plain',{});return (document.activeElement||document.body).dispatchEvent(new ClipboardEvent('paste',{{clipboardData:d,bubbles:true,cancelable:true}}))}})()",
            Value::from(text.as_str())
        );
        self.with(|t| t.ask(tab, "Runtime.evaluate", json!({"expression": takes, "returnByValue": true}), Then::Pasted(text)));
    }

    /// The answer to a [`Question`]. `text`: what was typed, or nothing where there was nothing to type.
    pub fn answer(&self, tab: Tab, yes: bool, text: &str) {
        self.with(|t| t.tell(tab, "Page.handleJavaScriptDialog", json!({"accept": yes, "promptText": text})));
    }

    /// The files a page asked for. None: it gets none.
    pub fn files(&self, tab: Tab, files: &[PathBuf]) {
        self.with(|t| {
            let wants = t.pages.get_mut(&tab).and_then(|p| p.wants.take());
            if let Some(node) = wants.filter(|_| !files.is_empty()) {
                let files: Vec<_> = files.iter().map(|f| f.to_string_lossy()).collect();
                t.tell(tab, "DOM.setFileInputFiles", json!({"files": files, "backendNodeId": node}));
            }
        });
    }

    /// Picks from the [`List`] that is open, by its [`Choice::number`]. `None` closes it.
    pub fn pick(&self, tab: Tab, number: Option<usize>) {
        self.with(|t| {
            if let Some(beside) = t.pages.get_mut(&tab).and_then(|p| p.listing.take()) {
                let n = number.map_or(-1, |n| n as i64);
                t.tell(tab, "Runtime.evaluate", json!({"expression": format!("polarisPick({n})"), "contextId": beside}));
            }
        });
    }

    /// Asks for a picture of what is in view.
    pub fn shoot(&self, tab: Tab) {
        self.with(|t| t.ask(tab, "Page.captureScreenshot", json!({"format": "png"}), Then::Shot));
    }

    /// Forgets the sign-ins of all sites.
    pub fn clear_cookies(&self) {
        self.with(|t| t.say("", 0, "Storage.clearCookies", json!({}), Then::Nothing));
    }

    /// Forgets what was kept of the sites' files. A tab is needed for it.
    pub fn clear_cache(&self, tab: Tab) {
        self.with(|t| t.tell(tab, "Network.clearBrowserCache", json!({})));
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.with(|t| {
            t.say("", 0, "Browser.close", json!({}), Then::Nothing);
            t.out = None;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Receiver;

    /// The other end of a talk: it answers as a browser does.
    struct Other {
        talk: Talk,
        said: Receiver<Vec<u8>>,
        history: Value,
        /// Where a page is that another one opened.
        frame: Value,
        targets: u32,
    }

    const VIEW: View = View { page: (400, 300), pixels: (600, 450), scale: 1.5 };

    impl Other {
        fn new() -> Other {
            let (out, said) = mpsc::channel();
            Other { talk: Talk::new(out), said, history: json!({"currentIndex": 0, "entries": []}), frame: Value::Null, targets: 0 }
        }

        /// With one tab that is there and shown.
        fn with_a_page() -> Other {
            let mut other = Other::new();
            other.talk.open(1, "http://localhost:3000/", VIEW);
            other.talk.show(1, true);
            other.answer_all();
            other
        }

        /// What was said since, unanswered.
        fn lines(&self) -> Vec<Value> {
            self.said.try_iter().map(|line| serde_json::from_slice(line.strip_suffix(&[0]).unwrap()).unwrap()).collect()
        }

        fn answer(&mut self, line: &Value) -> Vec<(Tab, News)> {
            let result = match line["method"].as_str().unwrap() {
                "Target.createTarget" => {
                    self.targets += 1;
                    json!({"targetId": format!("T{}", self.targets)})
                }
                "Target.attachToTarget" => json!({"sessionId": format!("line to {}", line["params"]["targetId"].as_str().unwrap())}),
                "Page.getNavigationHistory" => self.history.clone(),
                "Page.getFrameTree" => json!({"frameTree": {"frame": self.frame.clone()}}),
                _ => json!({}),
            };
            self.talk.hear(json!({"id": line["id"], "result": result}))
        }

        /// Answers until nothing more is said. The methods that were, and the news.
        fn answer_all(&mut self) -> (Vec<Value>, Vec<News>) {
            let (mut all, mut news) = (Vec::new(), Vec::new());
            loop {
                let lines = self.lines();
                if lines.is_empty() {
                    return (all, news);
                }
                for line in &lines {
                    news.extend(self.answer(line).into_iter().map(|(_, n)| n));
                }
                all.extend(lines);
            }
        }

        /// The first page says something.
        fn event(&mut self, method: &str, params: Value) -> Vec<News> {
            self.talk.hear(json!({"method": method, "sessionId": "line to T1", "params": params})).into_iter().map(|(_, n)| n).collect()
        }
    }

    fn methods(lines: &[Value]) -> Vec<&str> {
        lines.iter().map(|l| l["method"].as_str().unwrap()).collect()
    }

    fn place(news: &[News]) -> Option<&Place> {
        news.iter().rev().find_map(|n| match n {
            News::Place(p) => Some(p),
            _ => None,
        })
    }

    #[test]
    fn a_tab_is_made_fitted_and_then_goes_to_its_address() {
        let mut other = Other::new();
        other.talk.open(1, "http://localhost:3000/", VIEW);
        let (said, _) = other.answer_all();
        let order = methods(&said);
        assert_eq!(order[..3], ["Target.createTarget", "Target.attachToTarget", "Page.enable"]);
        let at = |m: &str| order.iter().position(|o| *o == m).unwrap_or_else(|| panic!("{m} was not said"));
        assert!(at("Page.addScriptToEvaluateOnNewDocument") < at("Page.navigate") && at("Emulation.setDeviceMetricsOverride") < at("Page.navigate"));
        let fit = &said[at("Emulation.setDeviceMetricsOverride")];
        assert_eq!((&fit["sessionId"], &fit["params"]["width"], &fit["params"]["deviceScaleFactor"]), (&json!("line to T1"), &json!(400), &json!(1.5)));
        assert_eq!(said[at("Emulation.setVisibleSize")]["params"], json!({"width": 600, "height": 450}));
        // Nobody looks at it yet.
        assert!(!order.contains(&"Page.startScreencast") && !order.contains(&"Emulation.setEmulatedMedia"));
        other.talk.show(1, true);
        other.talk.show(1, true);
        assert_eq!(methods(&other.lines()), ["Page.bringToFront", "Page.startScreencast"]);
        // The same size again is nothing to say, and with another one the pictures begin anew.
        other.talk.fit(1, VIEW);
        assert!(other.lines().is_empty());
        other.talk.fit(1, View::filling((800, 600), 1.5));
        let fitted = ["Emulation.setDeviceMetricsOverride", "Emulation.setVisibleSize", "Page.stopScreencast", "Page.startScreencast"];
        assert_eq!(methods(&other.lines()), fitted);
        other.talk.show(1, false);
        assert_eq!(methods(&other.lines()), ["Page.stopScreencast"]);
        // None of a page that nobody looks at.
        other.talk.fit(1, VIEW);
        assert_eq!(methods(&other.lines()), fitted[..2]);
    }

    #[test]
    fn a_page_goes_nowhere_before_it_heard_how_it_is_to_be() {
        let mut other = Other::new();
        other.talk.open(1, "http://localhost:3000/", VIEW);
        for _ in 0..2 {
            let line = other.lines().remove(0);
            other.answer(&line);
        }
        let said = other.lines();
        assert_eq!((said[0]["method"].as_str(), said.last().unwrap()["method"].as_str()), (Some("Page.enable"), Some("Runtime.evaluate")));
        // What comes meanwhile waits too, and the empty page it begins with is not the one that loads.
        assert!(other.event("Page.frameStoppedLoading", json!({"frameId": "T1"})).is_empty() && other.talk.pages[&1].place.loading);
        other.talk.show(1, true);
        other.talk.look(1, "dark");
        assert!(other.lines().is_empty());
        other.answer(said.last().unwrap());
        assert_eq!(methods(&other.lines()), ["Page.navigate", "Emulation.setEmulatedMedia", "Page.bringToFront", "Page.startScreencast"]);
        // A page that asks something the moment it is there runs, and does not get to the rest.
        other.talk.adopt(2, "P".into(), VIEW);
        let line = other.lines().remove(0);
        other.answer(&line);
        assert!(other.lines().iter().all(|l| l["method"] != "Page.getFrameTree"));
        let news = other.talk.hear(json!({"method": "Page.javascriptDialogOpening", "sessionId": "line to P", "params": {"type": "alert", "message": "Hello"}}));
        assert_eq!((news.len(), methods(&other.lines())), (1, vec!["Page.getFrameTree"]));
    }

    #[test]
    fn a_page_has_its_look_before_it_is_loaded() {
        let mut other = Other::new();
        other.talk.open(1, "http://localhost:3000/", VIEW);
        other.talk.look(1, "dark");
        let (said, _) = other.answer_all();
        let order = methods(&said);
        assert!(order.iter().position(|m| *m == "Emulation.setEmulatedMedia") < order.iter().position(|m| *m == "Page.navigate"));
        other.talk.look(1, "dark");
        assert!(other.lines().is_empty());
        other.talk.look(1, "light");
        assert_eq!(other.lines()[0]["params"]["features"], json!([{"name": "prefers-color-scheme", "value": "light"}]));
    }

    #[test]
    fn a_page_copies_only_right_after_a_press() {
        let mut other = Other::with_a_page();
        let copies = |other: &mut Other| other.event("Runtime.bindingCalled", json!({"name": "polarisCopies", "payload": "words"}));
        assert!(copies(&mut other).is_empty());
        other.talk.mouse(1, Mouse::Moved, (1.0, 1.0), Held::default());
        assert!(copies(&mut other).is_empty());
        other.talk.mouse(1, Mouse::Pressed(Button::Left, 1), (1.0, 1.0), Held::default());
        assert_eq!(copies(&mut other), [News::Copied("words".into())]);
        other.talk.pages.get_mut(&1).unwrap().pressed = Instant::now().checked_sub(PRESSED);
        assert!(copies(&mut other).is_empty());
        other.talk.key(1, Key { down: true, ..Key::default() });
        assert_eq!(copies(&mut other).len(), 1);
        assert!(other.event("Runtime.bindingCalled", json!({"name": "polarisCopies", "payload": ""})).is_empty(), "nothing was selected");
    }

    #[test]
    fn a_browser_without_a_window_goes_by_the_name_of_one_with() {
        let told = agent("Mozilla/5.0 HeadlessChrome/159.0.0.0 Safari/537.36", "HeadlessChrome/159.0.8154.112").unwrap();
        assert_eq!(told["userAgent"], "Mozilla/5.0 Chrome/159.0.0.0 Safari/537.36");
        let more = &told["userAgentMetadata"];
        assert_eq!((&more["brands"][0], &more["fullVersionList"][0]["version"]), (&json!({"brand": "Chromium", "version": "159"}), &json!("159.0.8154.112")));
        assert_eq!(agent("Mozilla/5.0 Chrome/159.0.0.0", "Chrome/159.0.8154.112"), None);
    }

    #[test]
    fn a_tab_closed_before_it_is_there_leaves_nothing_behind() {
        let mut other = Other::new();
        other.talk.open(1, "http://localhost:3000/", VIEW);
        other.talk.pages.remove(&1);
        assert_eq!(methods(&other.answer_all().0), ["Target.createTarget", "Target.closeTarget"]);
    }

    #[test]
    fn a_place_is_told_when_it_is_another_one() {
        let mut other = Other::with_a_page();
        assert!(place(&other.event("Page.frameStartedLoading", json!({"frameId": "T1"}))).unwrap().loading);
        // A frame of the page is not the page.
        assert!(other.event("Page.frameNavigated", json!({"frame": {"id": "F2", "parentId": "T1", "url": "http://ads.example/"}})).is_empty());
        let blank = json!({"id": 1, "url": "about:blank", "title": ""});
        other.history = json!({"currentIndex": 1, "entries": [blank, {"id": 4, "url": "http://localhost:3000/", "title": "Harbor"}]});
        let news = other.event("Page.frameNavigated", json!({"frame": {"id": "T1", "url": "http://localhost:3000/", "urlFragment": "#top"}}));
        assert_eq!(place(&news).unwrap().url, "http://localhost:3000/#top");
        let (_, news) = other.answer_all();
        let now = place(&news).unwrap();
        // The empty page a tab begins with is none to go back to.
        assert_eq!((now.title.as_str(), now.back, now.forward), ("Harbor", false, false));
        other.history = json!({"currentIndex": 2, "entries": [blank, {"id": 4, "url": "http://localhost:3000/", "title": "Harbor"}, {"id": 7, "url": "http://localhost:3000/a", "title": "localhost:3000/a"}]});
        other.event("Page.navigatedWithinDocument", json!({"frameId": "T1", "url": "http://localhost:3000/a"}));
        let (_, news) = other.answer_all();
        let now = place(&news).unwrap();
        assert_eq!((now.title.as_str(), now.back, now.forward), ("", true, false), "an address is no title");
        // Asked at the wrong moment, the browser speaks of the page before.
        other.event("Page.navigatedWithinDocument", json!({"frameId": "T1", "url": "http://localhost:3000/b"}));
        other.history["entries"][2]["title"] = "Berths".into();
        assert_eq!(place(&other.answer_all().1).map(|p| p.title.as_str()).unwrap_or_default(), "");
        other.talk.step(1, -1);
        other.talk.step(1, 1);
        let said = other.lines();
        assert_eq!((said.len(), &said[0]["params"]["entryId"]), (1, &json!(4)));
        assert_eq!(place(&other.event("Page.frameStoppedLoading", json!({"frameId": "T1"}))).map(|p| p.loading), Some(false));
        assert!(other.event("Page.frameStoppedLoading", json!({"frameId": "T1"})).is_empty(), "nothing new");
    }

    #[test]
    fn an_address_without_a_page_says_why() {
        let mut other = Other::with_a_page();
        other.talk.go(1, "http://localhost:9/");
        let line = other.lines().remove(0);
        let news = other.talk.hear(json!({"id": line["id"], "result": {"frameId": "T1", "errorText": "net::ERR_CONNECTION_REFUSED"}}));
        assert!(matches!(&news[..], [(1, News::Place(p))] if p.failed.as_deref() == Some("ERR_CONNECTION_REFUSED") && !p.loading && p.url == "http://localhost:9/"));
        // One that another took the place of is no failure.
        other.talk.go(1, "http://localhost:3000/a.zip");
        other.talk.go(1, "http://localhost:3000/b.zip");
        let lines = other.lines();
        let aborted = |line: &Value| json!({"id": line["id"], "result": {"errorText": "net::ERR_ABORTED"}});
        assert!(other.talk.hear(aborted(&lines[0])).is_empty());
        // After one that was a file the page is the one before, which the window has to hear of.
        assert!(matches!(&other.talk.hear(aborted(&lines[1]))[..], [(1, News::Place(p))] if p.url == "http://localhost:9/"));
        // Gone back to, there is only the browser's own page to ask.
        assert!(other.event("Page.frameNavigated", json!({"frame": {"id": "T1", "url": "chrome-error://chromewebdata/", "unreachableUrl": "http://gone.example/"}})).is_empty());
        let line = other.lines().remove(0);
        let news: Vec<_> = other.talk.hear(json!({"id": line["id"], "result": {"result": {"value": "ERR_NAME_NOT_RESOLVED"}}})).into_iter().map(|(_, n)| n).collect();
        let now = place(&news).unwrap();
        assert_eq!((now.url.as_str(), now.failed.as_deref()), ("http://gone.example/", Some("ERR_NAME_NOT_RESOLVED")));
        other.event("Page.frameNavigated", json!({"frame": {"id": "T1", "url": "http://localhost:3000/"}}));
        assert_eq!(other.talk.pages[&1].place.failed, None);
    }

    #[test]
    fn moves_and_the_wheel_go_one_at_a_time() {
        let mut other = Other::with_a_page();
        let held = Held::default();
        for x in 1..=5 {
            other.talk.mouse(1, Mouse::Moved, (x as f32, 9.0), held);
        }
        let first = other.lines();
        assert_eq!((first.len(), &first[0]["params"]["x"]), (1, &json!(1.0)));
        other.answer(&first[0]);
        let next = other.lines();
        assert_eq!((next.len(), &next[0]["params"]["x"]), (1, &json!(5.0)), "the ones between are of no use");
        // A press is not held up, and comes where the mouse went before.
        other.talk.mouse(1, Mouse::Moved, (8.0, 9.0), held);
        other.talk.mouse(1, Mouse::Pressed(Button::Left, 1), (8.0, 9.0), Held { shift: true, ..held });
        let press = other.lines();
        assert_eq!(press.iter().map(|l| l["params"]["type"].as_str().unwrap()).collect::<Vec<_>>(), ["mouseMoved", "mousePressed"]);
        assert_eq!((&press[1]["params"]["buttons"], &press[1]["params"]["modifiers"]), (&json!(1), &json!(8)));
        for _ in 0..3 {
            other.talk.mouse(1, Mouse::Rolled(0.0, 40.0), (8.0, 9.0), held);
        }
        let roll = other.lines();
        assert_eq!((roll.len(), &roll[0]["params"]["deltaY"]), (1, &json!(40.0)));
        other.answer(&roll[0]);
        assert_eq!(other.lines()[0]["params"]["deltaY"], json!(80.0), "what came meanwhile, in one");
    }

    #[test]
    fn what_is_dragged_is_dropped_where_the_button_is_let_go() {
        let mut other = Other::with_a_page();
        let held = Held::default();
        other.talk.mouse(1, Mouse::Pressed(Button::Left, 1), (10.0, 10.0), held);
        other.lines();
        other.event("Input.dragIntercepted", json!({"data": {"items": [{"mimeType": "text/plain", "data": "x"}]}}));
        other.talk.mouse(1, Mouse::Moved, (20.0, 10.0), held);
        other.talk.mouse(1, Mouse::Released(Button::Left, 1), (30.0, 10.0), held);
        let said = other.lines();
        assert_eq!(said.iter().map(|l| l["params"]["type"].as_str().unwrap()).collect::<Vec<_>>(), ["dragEnter", "dragOver", "drop", "mouseReleased"]);
        assert_eq!((&said[2]["params"]["x"], &said[2]["params"]["data"]["items"][0]["data"]), (&json!(30.0), &json!("x")));
        // From then on it is a mouse again.
        other.talk.mouse(1, Mouse::Moved, (40.0, 10.0), held);
        assert_eq!(other.lines()[0]["method"], "Input.dispatchMouseEvent");
    }

    #[test]
    fn a_page_can_open_one_and_close_itself() {
        let mut other = Other::with_a_page();
        let made = |target: &str, opener: &str| json!({"method": "Target.targetCreated", "params": {"targetInfo": {"targetId": target, "type": "page", "openerId": opener}}});
        assert!(other.talk.hear(made("X", "somebody")).is_empty(), "none of ours");
        assert_eq!(other.talk.hear(made("P", "T1")), [(1, News::Opened { target: "P".into() })]);
        // It was at its address before there was a line to it.
        other.frame = json!({"id": "P", "url": "http://localhost:3000/new", "urlFragment": "#top"});
        other.talk.adopt(2, "P".into(), VIEW);
        let (said, news) = other.answer_all();
        assert!(methods(&said).contains(&"Emulation.setVisibleSize") && !methods(&said).contains(&"Page.navigate"), "it goes its own way");
        assert_eq!(place(&news).map(|p| (p.url.as_str(), p.loading)), Some(("http://localhost:3000/new#top", false)));
        // One that goes nowhere is no more than an empty page.
        other.frame = json!({"id": "Q", "url": "about:blank"});
        other.talk.adopt(3, "Q".into(), VIEW);
        assert_eq!(place(&other.answer_all().1).map(|p| (p.url.as_str(), p.loading)), Some(("about:blank", false)));
        other.talk.pages.remove(&3);
        assert_eq!(other.talk.hear(json!({"method": "Target.targetDestroyed", "params": {"targetId": "P"}})), [(2, News::Closed)]);
        assert_eq!(other.talk.pages.keys().collect::<Vec<_>>(), [&1]);
    }

    #[test]
    fn the_next_picture_waits_until_this_one_was_seen() {
        let mut other = Other::with_a_page();
        assert_eq!(other.event("Page.screencastFrame", json!({"data": "cG5n", "sessionId": 7})), [News::Picture(b"png".to_vec())]);
        assert!(other.lines().is_empty());
        other.talk.next_pictures();
        let said = other.lines();
        assert_eq!((said.len(), said[0]["method"].as_str(), &said[0]["params"]["sessionId"]), (1, Some("Page.screencastFrameAck"), &json!(7)));
    }

    #[test]
    fn a_list_is_shown_where_its_field_was_pressed() {
        let mut other = Other::with_a_page();
        // Pressed in a frame that begins 100 further right and 50 further down, at one and a half the size.
        other.talk.mouse(1, Mouse::Pressed(Button::Left, 1), (180.0, 90.0), Held::default());
        let list = json!({"list": {"x": 15, "y": 5, "w": 60, "h": 20, "dx": 5, "dy": 5, "now": 1, "choices": [{"n": 0, "words": "One", "group": "", "off": false}, {"n": 2, "words": "Three", "group": "Odd", "off": true}]}});
        let news = other.event("Runtime.bindingCalled", json!({"name": "polarisTells", "payload": list.to_string(), "executionContextId": 12}));
        let [News::List(list)] = &news[..] else { panic!("{news:?}") };
        assert_eq!((list.at, list.chosen, list.choices.len()), ([115.0, 55.0, 60.0, 20.0], 1, 2));
        assert_eq!(list.choices[1], Choice { number: 2, words: "Three".into(), group: "Odd".into(), off: true });
        assert_eq!(other.talk.pages[&1].listing, Some(12));
        assert_eq!(other.event("Runtime.bindingCalled", json!({"name": "polarisTells", "payload": "{\"pointer\":\"text\"}", "executionContextId": 12})), [News::Pointer("text".into())]);
    }

    #[test]
    fn addresses_as_people_type_them() {
        for (typed, meant) in [
            ("localhost:5173", "http://localhost:5173"),
            (" 127.0.0.1/a ", "http://127.0.0.1/a"),
            ("[::1]:80/", "http://[::1]:80/"),
            ("shop.localhost:3000", "http://shop.localhost:3000"),
            (":3000", "http://localhost:3000"),
            ("8080", "http://localhost:8080"),
            ("example.com/a?b=c", "https://example.com/a?b=c"),
            ("localhostess.com", "https://localhostess.com"),
            ("HTTP://example.com", "HTTP://example.com"),
        ] {
            assert_eq!(address(typed).as_deref(), Some(meant), "{typed}");
        }
        for typed in ["", "  ", "two words", "file:///etc/passwd", "javascript://x", "http://", "/path"] {
            assert_eq!(address(typed), None, "{typed}");
        }
    }

    #[test]
    fn an_address_is_shown_without_its_sign_in() {
        let url = "https://me:pass@example.com:8443/a?b=c@d#e";
        assert_eq!((host(url), label(url)), ("example.com:8443", "example.com:8443/a?b=c@d#e"));
        assert_eq!((host("http://localhost:3000/"), label("http://localhost:3000/")), ("localhost:3000", "localhost:3000"));
        assert_eq!(label("http://localhost:3000/a/"), "localhost:3000/a/");
        assert_eq!(label("http://localhost:3000?a/"), "localhost:3000?a/");
        assert_eq!((host("about:blank"), label("about:blank"), host("file:///etc")), ("", "about:blank", ""));
    }

    #[test]
    fn a_browser_in_a_snap_is_told_from_others() {
        let dir = std::env::temp_dir().join(format!("polaris-snap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, words: &str| {
            std::fs::write(dir.join(name), words).unwrap();
            dir.join(name)
        };
        assert!(is_snap(&file("chromium-browser", "#!/bin/sh\nexec /snap/bin/chromium \"$@\"\n")));
        assert!(!is_snap(&file("google-chrome", "#!/bin/bash\nexec -a \"$0\" \"$HERE/chrome\" \"$@\"\n")));
        assert!(!is_snap(&dir.join("none")));
        let snap = file("snap", "");
        #[cfg(unix)]
        let snap = {
            std::os::unix::fs::symlink(&snap, dir.join("chromium")).unwrap();
            dir.join("chromium")
        };
        assert!(is_snap(&snap));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_page_is_in_the_list_once_and_on_top() {
        let mut visits = vec![];
        remember(&mut visits, "http://me:pass@localhost:3000/", "Harbor", 1);
        remember(&mut visits, "http://localhost:3000/a", "", 2);
        remember(&mut visits, "http://localhost:3000/", "", 3);
        remember(&mut visits, "about:blank", "", 4);
        let visit = |url: &str, title: &str, at: u64| Visit { url: url.into(), title: title.into(), at };
        assert_eq!(visits, [visit("http://localhost:3000/", "Harbor", 3), visit("http://localhost:3000/a", "", 2)]);
        for n in 0..60 {
            remember(&mut visits, &format!("http://localhost:3000/{n}"), &"x".repeat(600), n);
        }
        assert_eq!((visits.len(), visits[0].at, visits[0].title.len()), (VISITS, 59, TITLE));
    }

    #[test]
    fn a_mac_is_told_what_a_key_does() {
        let key = |key: &str, shift: bool| Key { down: true, key: key.into(), held: Held { meta: true, shift, ..Held::default() }, ..Key::default() };
        assert_eq!((mac_command(&key("a", false)), mac_command(&key("c", false))), (Some("selectAll"), Some("copy")));
        assert_eq!((mac_command(&key("z", false)), mac_command(&key("Z", true))), (Some("undo"), Some("redo")));
        assert_eq!(mac_command(&key("ArrowLeft", true)), Some("moveToLeftEndOfLineAndModifySelection"));
        assert_eq!(mac_command(&key("r", false)), None);
        assert_eq!(mac_command(&Key { down: false, ..key("a", false) }), None);
        assert_eq!(mac_command(&Key { held: Held::default(), ..key("a", false) }), None);
    }

    #[test]
    fn a_page_fills_its_place_at_every_scale() {
        assert_eq!(View::filling((600, 450), 1.5), VIEW);
        assert_eq!(View::filling((701, 1), 1.5).page, (468, 1), "no strip is left at the edge");
        assert_eq!(View::filling((0, 0), 1.0), View { page: (1, 1), pixels: (1, 1), scale: 1.0 });
    }

    #[test]
    fn a_browser_is_asked_to_end_and_its_pipe_closed() {
        let (from, mut says) = std::io::pipe().unwrap();
        let (hears, to) = std::io::pipe().unwrap();
        let (up, started) = mpsc::channel();
        let (news, told) = mpsc::channel();
        let browser = Browser::over(from, to, Arc::new(move |tab, n| news.send((tab, n)).unwrap()), up);
        let mut lines = BufReader::new(hears).split(0).map(|l| serde_json::from_slice::<Value>(&l.unwrap()).unwrap());
        assert_eq!(lines.next().unwrap()["method"], "Browser.getVersion");
        says.write_all(b"{\"id\":1,\"result\":{\"userAgent\":\"HeadlessChrome/1\"}}\0").unwrap();
        started.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(browser.with(|t| t.agent.clone()).unwrap()["userAgent"], "Chrome/1");
        browser.open(3, "http://localhost:1/", VIEW);
        let id = lines.find(|l| l["method"] == "Target.createTarget").unwrap()["id"].clone();
        says.write_all(format!("{}\0", json!({"id": id, "error": {"message": "no more"}})).as_bytes()).unwrap();
        assert!(matches!(told.recv_timeout(Duration::from_secs(20)), Ok((3, News::Place(p))) if p.failed.as_deref() == Some("no more")));
        drop(browser);
        assert_eq!(lines.next().unwrap()["method"], "Browser.close");
        assert!(lines.next().is_none(), "the pipe is closed");
    }

    /// With the browser of this computer, if it has one: `cargo test -p polaris-core -- --ignored a_browser_of_this_computer`.
    #[test]
    #[ignore = "starts a browser"]
    fn a_browser_of_this_computer_shows_a_page_that_can_be_used() {
        let Some(program) = find() else { return eprintln!("there is no browser here") };
        let page = r#"<!doctype html><title>Harbor</title><body style="margin:0;font:16px sans-serif"><button style="position:absolute;left:0;top:0;width:200px;height:100px" onclick="document.title='Pressed'">Press</button>
<select style="position:absolute;left:0;top:120px;width:200px;height:40px" onchange="document.title=this.value"><option>One<option>Two</select><input style="position:absolute;left:0;top:200px;width:200px;height:40px" oninput="document.title=this.value">
<p style="position:absolute;left:0;top:260px;width:380px">Some words to select</p><button style="position:absolute;left:220px;top:0;width:100px;height:40px" onclick="navigator.clipboard.writeText('by a button')">Copy</button>
<button style="position:absolute;left:220px;top:60px;width:100px;height:40px" onclick="getSelection().selectAllChildren(document.querySelector('p'));document.execCommand('copy')">Copy</button><a style="position:absolute;left:220px;top:120px;width:100px;height:40px" href="/other" target="_blank">Another</a><div style="height:3000px">"#;
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            // Browsers open more connections than they use at once: none may keep the others waiting.
            for mut stream in server.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut ask = [0; 4096];
                    let _ = stream.read(&mut ask);
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}", page.len());
                });
            }
        });
        let profile = std::env::temp_dir().join(format!("polaris-browser-test-{}", std::process::id()));
        let (news, told) = mpsc::channel();
        let browser = Browser::start(&program, &profile, move |tab, n| drop(news.send((tab, n)))).unwrap();
        let mut size = (0, 0);
        let mut wait = |what: &str, until: &mut dyn FnMut(&News) -> bool| {
            let end = Instant::now() + Duration::from_secs(30);
            loop {
                match told.recv_timeout(end.saturating_duration_since(Instant::now())) {
                    Ok((_, n)) => {
                        if let News::Picture(png) = &n {
                            let number = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
                            size = (number(16), number(20));
                        }
                        if until(&n) {
                            return size;
                        }
                    }
                    Err(_) => panic!("{what} did not happen"),
                }
            }
        };
        let titled = |title: &'static str| move |n: &News| matches!(n, News::Place(p) if p.title == title);
        browser.open(1, &format!("http://127.0.0.1:{port}/"), VIEW);
        browser.show(1, true);
        wait("the page", &mut titled("Harbor"));
        wait("a picture in the pixels of the screen", &mut |n| matches!(n, News::Picture(_)));
        let click = |x: f32, y: f32| {
            for does in [Mouse::Moved, Mouse::Pressed(Button::Left, 1), Mouse::Released(Button::Left, 1)] {
                browser.mouse(1, does, (x * 1.5, y * 1.5), Held::default());
            }
        };
        click(100.0, 50.0);
        wait("the press of the button", &mut titled("Pressed"));
        // The list of a field is told, and picked from.
        click(100.0, 140.0);
        let mut listed = None;
        wait("the list", &mut |n| {
            if let News::List(l) = n {
                listed = Some(l.clone());
            }
            listed.is_some()
        });
        let listed = listed.unwrap();
        assert_eq!(listed.choices.iter().map(|c| c.words.as_str()).collect::<Vec<_>>(), ["One", "Two"]);
        assert!((listed.at[1] - 120.0).abs() < 2.0, "{:?}", listed.at);
        browser.pick(1, Some(1));
        wait("the choice", &mut titled("Two"));
        click(100.0, 220.0);
        browser.key(1, Key { down: true, key: "a".into(), code: "KeyA".into(), number: 65, text: Some("a".into()), ..Key::default() });
        browser.paste(1, "b \u{fc}".into());
        wait("what was typed and pasted", &mut titled("ab \u{fc}"));
        browser.key(1, Key { down: true, key: "a".into(), code: "KeyA".into(), number: 65, held: Held { ctrl: !cfg!(target_os = "macos"), meta: cfg!(target_os = "macos"), ..Held::default() }, ..Key::default() });
        browser.key(1, Key { down: true, key: "c".into(), code: "KeyC".into(), number: 67, held: Held { ctrl: !cfg!(target_os = "macos"), meta: cfg!(target_os = "macos"), ..Held::default() }, ..Key::default() });
        wait("the copy of all that was typed", &mut |n| *n == News::Copied("ab \u{fc}".into()));
        click(270.0, 20.0);
        wait("a copy by the page's script", &mut |n| *n == News::Copied("by a button".into()));
        click(270.0, 80.0);
        wait("a copy of the page's selection", &mut |n| *n == News::Copied("Some words to select".into()));
        // A page that this one opens may be there before it is heard of.
        click(270.0, 140.0);
        let mut target = String::new();
        wait("another page", &mut |n| {
            if let News::Opened { target: t } = n {
                target = t.clone();
            }
            !target.is_empty()
        });
        std::thread::sleep(Duration::from_millis(500));
        browser.adopt(2, target, VIEW);
        wait("its address", &mut |n| matches!(n, News::Place(p) if p.url.ends_with("/other") && p.title == "Harbor"));
        browser.close(2);
        browser.shoot(1);
        wait("a picture that was asked for", &mut |n| matches!(n, News::Shot(_)));
        // Another size, and what is known of a place that does not answer.
        for (at, pixels) in [(901, 700), (640, 700), (640, 380), (1200, 380), (1200, 900), (901, 700)].into_iter().enumerate() {
            browser.fit(1, View::filling(pixels, if at % 2 == 0 { 2.0 } else { 1.5 }));
            let bytes = [pixels.0.to_be_bytes(), pixels.1.to_be_bytes()].concat();
            assert_eq!(wait("a picture of another size", &mut |n| matches!(n, News::Picture(p) if p[16..24] == bytes)), pixels);
        }
        browser.go(1, "http://127.0.0.1:9/");
        wait("the reason", &mut |n| matches!(n, News::Place(p) if p.failed.is_some() && p.back));
        browser.back(1);
        wait("the page before", &mut |n| matches!(n, News::Place(p) if p.failed.is_none() && p.forward && !p.back && p.title == "ab \u{fc}"));
        drop(browser);
        wait("its end", &mut |n| *n == News::Ended);
        let _ = std::fs::remove_dir_all(profile);
    }
}
