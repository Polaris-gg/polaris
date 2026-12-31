//! The talk with a browser: what it is told, and what its pages say.

use super::still::{Taken, clock};
use super::*;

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

/// What to do with an answer.
pub(super) enum Then {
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
    Heard,
    Icon,
    Pasted(String),
    Shot,
    Marked,
    Makers,
    Pictured,
    /// The marks are gone, and this is what was marked.
    Unmarked(Option<Box<Marked>>),
    /// It has to do with the page's recording.
    Film(Step),
}

#[derive(Default)]
pub(super) struct Page {
    /// What the browser calls it, and the line to it. Empty until it is there.
    pub(super) target: String,
    pub(super) session: String,
    /// What it is to be told once there is a line, and once it heard how it is to be.
    pub(super) early: Vec<(&'static str, Value, Then)>,
    pub(super) waits: bool,
    /// Another page opened it: it goes its own way.
    pub(super) adopted: bool,
    pub(super) shown: bool,
    pub(super) view: View,
    /// What it hears when it asks whether the reader wants it dark. Empty: what the system says.
    pub(super) look: &'static str,
    pub(super) place: Place,
    pub(super) told: Place,
    /// The pages it was on.
    pub(super) been: Vec<i64>,
    pub(super) now: usize,
    /// Moves go one at a time, and so does the wheel: a slow page would have a queue of them.
    pub(super) moving: bool,
    pub(super) move_to: Option<Value>,
    pub(super) rolling: bool,
    pub(super) roll_by: Option<(Value, f32, f32)>,
    /// The mouse: which buttons are down, where it is, and where it was pressed.
    pub(super) down: u8,
    pub(super) at: (f32, f32),
    /// When a button or a key was pressed on it last.
    pub(super) pressed: Option<Instant>,
    /// What is being dragged across the page.
    pub(super) dragged: Option<Value>,
    /// The field that wants files, and where the list that is open can be picked from.
    pub(super) wants: Option<i64>,
    pub(super) listing: Option<i64>,
    /// Where the scripts beside the page itself run, not those of the frames in it.
    pub(super) beside: Option<i64>,
    /// Parts of it are pointed at, and what is known so far of those that were asked for.
    pub(super) marking: bool,
    pub(super) marked: Option<Marked>,
    pub(super) taken: Taken,
}

impl Page {
    pub(super) fn is_there(&self) -> bool {
        !self.session.is_empty() && !self.waits
    }
}

/// Both sides' view of the talk.
pub(super) struct Talk {
    /// `None`: it is over.
    pub(super) out: Option<Sender<Vec<u8>>>,
    pub(super) last: u64,
    pub(super) asked: BTreeMap<u64, (Tab, Then)>,
    pub(super) pages: BTreeMap<Tab, Page>,
    /// The pages that are recorded.
    pub(super) films: BTreeMap<Tab, Film>,
    /// Pictures that were shown since: (line, number).
    pub(super) seen: Vec<(Tab, String, i64)>,
    /// The page a picture just came of, and whether it may look different by now.
    pub(super) looked: Option<(Tab, bool)>,
    /// The browser answers.
    pub(super) started: bool,
    /// What it calls itself towards sites, unless that is its own name.
    pub(super) agent: Option<Value>,
}

impl Talk {
    pub(super) fn new(out: Sender<Vec<u8>>) -> Talk {
        Talk { out: Some(out), last: 0, asked: BTreeMap::new(), pages: BTreeMap::new(), films: BTreeMap::new(), seen: Vec::new(), looked: None, started: false, agent: None }
    }

    /// Says something to the browser (no `session`) or a page.
    pub(super) fn say(&mut self, session: &str, tab: Tab, method: &str, params: Value, then: Then) {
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

    pub(super) fn begin(&mut self) {
        self.say("", 0, "Browser.getVersion", json!({}), Then::Started);
        self.say("", 0, "Target.setDiscoverTargets", json!({"discover": true}), Then::Nothing);
        self.say("", 0, "Browser.setDownloadBehavior", json!({"behavior": "deny", "eventsEnabled": true}), Then::Nothing);
        // Into the browser's own clipboard. What gets into the user's is decided in `page_says`.
        self.say("", 0, "Browser.setPermission", json!({"permission": {"name": "clipboard-write"}, "setting": "granted"}), Then::Nothing);
    }

    /// Asks a page, now or once it is there.
    pub(super) fn ask(&mut self, tab: Tab, method: &'static str, params: Value, then: Then) {
        let Some(page) = self.pages.get_mut(&tab) else { return };
        if !page.is_there() {
            page.early.push((method, params, then));
        } else {
            let session = page.session.clone();
            self.say(&session, tab, method, params, then);
        }
    }

    pub(super) fn tell(&mut self, tab: Tab, method: &'static str, params: Value) {
        self.ask(tab, method, params, Then::Nothing);
    }

    pub(super) fn open(&mut self, tab: Tab, url: &str, view: View) {
        self.pages.insert(tab, Page { view, place: Place { url: url.into(), loading: true, ..Place::default() }, ..Page::default() });
        self.go(tab, url);
        self.say("", tab, "Target.createTarget", json!({"url": "about:blank", "newWindow": true}), Then::Made);
    }

    pub(super) fn adopt(&mut self, tab: Tab, target: String, view: View) {
        // Until it is known where it is: it may have gone there before there was a line to it.
        let place = Place { url: "about:blank".into(), loading: true, ..Place::default() };
        self.pages.insert(tab, Page { view, target: target.clone(), adopted: true, place, ..Page::default() });
        self.say("", tab, "Target.attachToTarget", json!({"targetId": target, "flatten": true}), Then::Attached);
    }

    pub(super) fn go(&mut self, tab: Tab, url: &str) {
        self.ask(tab, "Page.navigate", json!({"url": url}), Then::Went(url.to_owned()));
    }

    /// One page back (-1) or forward (1).
    pub(super) fn step(&mut self, tab: Tab, by: isize) {
        let entry = self.pages.get(&tab).and_then(|p| p.been.get(p.now.checked_add_signed(by)?));
        if let Some(&entry) = entry {
            self.tell(tab, "Page.navigateToHistoryEntry", json!({"entryId": entry}));
        }
    }

    pub(super) fn fit(&mut self, tab: Tab, view: View) {
        let Some(page) = self.pages.get_mut(&tab) else { return };
        if std::mem::replace(&mut page.view, view) != view {
            self.fit_now(tab);
        }
    }

    /// The page is laid out for its size, and drawn as large as its picture is on the screen.
    fn fit_now(&mut self, tab: Tab) {
        let Some(View { page, pixels, scale }) = self.pages.get(&tab).map(|page| page.view) else { return };
        let size = json!({"width": page.0, "height": page.1, "deviceScaleFactor": scale, "scale": scale, "mobile": false, "dontSetVisibleSize": true});
        self.tell(tab, "Emulation.setDeviceMetricsOverride", size);
        self.tell(tab, "Emulation.setVisibleSize", json!({"width": pixels.0, "height": pixels.1}));
        // Chrome often leaves out the picture of the new size unless the pictures begin anew.
        self.renew(tab);
    }

    pub(super) fn look(&mut self, tab: Tab, look: &'static str) {
        let Some(page) = self.pages.get_mut(&tab) else { return };
        if std::mem::replace(&mut page.look, look) != look && !page.session.is_empty() {
            self.look_now(tab, look);
        }
    }

    fn look_now(&mut self, tab: Tab, look: &'static str) {
        self.tell(tab, "Emulation.setEmulatedMedia", json!({"features": [{"name": "prefers-color-scheme", "value": look}]}));
    }

    /// Pictures are only taken of pages that are looked at.
    pub(super) fn show(&mut self, tab: Tab, on: bool) {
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
        // One that is recorded goes on out of sight.
        if self.films.contains_key(&tab) { self.renew(tab) } else { self.pictures(tab, on) }
    }

    pub(super) fn pictures(&mut self, tab: Tab, on: bool) {
        if on {
            self.tell(tab, "Page.startScreencast", json!({"format": "png", "maxWidth": 16384, "maxHeight": 16384, "everyNthFrame": 1}));
        } else {
            self.tell(tab, "Page.stopScreencast", json!({}));
        }
    }

    /// Takes a picture of a page as it is now.
    pub(super) fn renew(&mut self, tab: Tab) {
        if self.is_taken(tab) {
            self.pictures(tab, false);
            self.pictures(tab, true);
            if let Some(page) = self.pages.get_mut(&tab) {
                page.taken.renewed(clock());
            }
        }
    }

    pub(super) fn mouse(&mut self, tab: Tab, does: Mouse, at: (f32, f32), held: Held) {
        self.film_mouse(tab, does, at);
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
                page.pressed = pressed.then(Instant::now).or(page.pressed);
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

    pub(super) fn key(&mut self, tab: Tab, key: Key) {
        self.film_key(tab, &key);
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
    pub(super) fn hear(&mut self, mut m: Value) -> Vec<(Tab, News)> {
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
            None => match self.film_of("", &session) {
                Some(tab) if method == "Runtime.bindingCalled" => self.film_says(tab, &p),
                _ => Vec::new(),
            },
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
                    let mut news = self.film_left(tab);
                    self.pages.remove(&tab);
                    news.push((tab, News::Closed));
                    news
                }
                None => self.film_of(p["targetId"].as_str().unwrap_or_default(), "").map_or_else(Vec::new, |tab| self.film_gone(tab)),
            },
            "Target.targetCrashed" => {
                let Some(tab) = self.tab_of(&p["targetId"]) else {
                    return self.film_of(p["targetId"].as_str().unwrap_or_default(), "").map_or_else(Vec::new, |tab| self.film_gone(tab));
                };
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
                self.seen.push((tab, page.session.clone(), p["sessionId"].as_i64().unwrap_or_default()));
                let (newest, unsure) = page.taken.came(p["metadata"]["timestamp"].as_f64(), clock());
                self.looked = Some((tab, unsure));
                if !newest {
                    return Vec::new();
                }
                self.film_picture(tab, &p["data"]);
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
            "Runtime.executionContextCreated" if p["context"]["name"] == "polaris" && p["context"]["auxData"]["frameId"].as_str() == Some(&page.target) => {
                page.beside = p["context"]["id"].as_i64();
                Vec::new()
            }
            "Runtime.executionContextsCleared" => {
                (page.beside, page.marked) = (None, None);
                std::mem::take(&mut page.marking).then_some((tab, News::Unmarked)).into_iter().collect()
            }
            "Runtime.bindingCalled" if p["name"] == "polarisTells" => {
                let said: Value = p["payload"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
                if said["marks"].is_object() {
                    let at = serde_json::from_value(said["marks"]["at"].clone()).unwrap_or_default();
                    return if page.marking { vec![(tab, News::Marks(at, said["marks"]["n"].as_u64().unwrap_or_default() as usize))] } else { Vec::new() };
                }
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
            Then::Heard => {
                if let Some(page) = self.pages.get_mut(&tab) {
                    page.taken.heard(clock());
                }
                Vec::new()
            }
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
            Then::Marked | Then::Makers => {
                if let Some(page) = self.pages.get_mut(&tab) {
                    match &mut page.marked {
                        Some(marked) if matches!(then, Then::Makers) => marked.made(value.clone()),
                        marked => *marked = serde_json::from_value(value.clone()).ok(),
                    }
                }
                Vec::new()
            }
            Then::Pictured => self.all_marked(tab, r["data"].as_str().and_then(unbase64)),
            Then::Unmarked(marked) => vec![(tab, News::Marked(marked))],
            Then::Film(step) => self.film_answered(tab, step, m),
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
        for source in [MARKS, SCRIPT] {
            self.tell(tab, "Page.addScriptToEvaluateOnNewDocument", json!({"source": source, "worldName": "polaris", "runImmediately": true}));
        }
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
    pub(super) fn next_pictures(&mut self) {
        for (tab, session, number) in std::mem::take(&mut self.seen) {
            self.say(&session, tab, "Page.screencastFrameAck", json!({"sessionId": number}), Then::Heard);
        }
    }
}

/// A page without a title gets its address for one, which is shown anyway.
pub(super) fn title_of(title: &str, url: &str) -> String {
    if url.split_once("://").is_some_and(|(_, rest)| rest.trim_end_matches('/') == title.trim_end_matches('/')) || url == title { String::new() } else { title.to_owned() }
}

/// What a key does in a text on a Mac: there the system says so, and the key alone does nothing.
pub(super) fn mac_command(key: &Key) -> Option<&'static str> {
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

pub(super) fn list_of(said: &Value, pressed: (f32, f32), scale: f32) -> Option<List> {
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
pub(super) fn agent(own: &str, product: &str) -> Option<Value> {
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
pub(super) const REASON: &str = "(window.loadTimeDataRaw&&loadTimeDataRaw.errorCode)||(document.querySelector('.error-code')||{}).textContent||''";

/// The site's sign, drawn anew as a small PNG: it can be of any kind of picture.
pub(super) const ICON: &str = r#"(async()=>{const l=[...document.querySelectorAll('link[rel~="icon"]')].pop();const i=new Image();
i.src=l?l.href:new URL('/favicon.ico',location.href).href;await i.decode();
const c=document.createElement('canvas');c.width=c.height=64;c.getContext('2d').drawImage(i,0,0,64,64);return c.toDataURL('image/png')})()"#;

/// Runs in each page: what its scripts copy goes to [`SCRIPT`] too, which tells it.
pub(super) const COPIES: &str = r#"(()=>{const c=globalThis.Clipboard&&Clipboard.prototype;if(!c||!c.writeText)return;
const tell=t=>document.dispatchEvent(new CustomEvent('polaris-copies',{detail:String(t)})),text=c.writeText,items=c.write;
c.writeText=function(t){tell(t);return text.apply(this,arguments)};
c.write=function(all){try{for(const i of all)if(i.types.includes('text/plain'))i.getType('text/plain').then(b=>b.text()).then(tell)}catch{}return items.apply(this,arguments)}})()"#;

/// Runs beside each page, where the page cannot see it: tells its title, how the pointer looks
/// there, which `<select>` was pressed, and what is copied. Browsers do not copy passwords.
pub(super) const SCRIPT: &str = r#"(()=>{
const tell=w=>polarisTells(JSON.stringify(w));
let last='',title='',open=null;
globalThis.polarisAnew=()=>{last=''};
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
