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
            // The page that makes a video is ready.
            "Runtime.evaluate" if line["params"]["expression"].as_str().is_some_and(|e| e.contains("MediaRecorder")) => json!({"result": {"objectId": "maker"}}),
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
fn parts_of_a_page_are_pointed_at_beside_it() {
    let mut other = Other::with_a_page();
    let world = |id: u32, frame: &str| json!({"context": {"id": id, "name": "polaris", "auxData": {"frameId": frame}}});
    // Nothing is there yet that could do it.
    assert!(!other.talk.mark(1, Some(json!({"tool": "select"}))));
    assert!(other.lines().is_empty());
    other.event("Runtime.executionContextCreated", world(7, "T1"));
    other.event("Runtime.executionContextCreated", world(8, "a frame in it"));
    let told = |n: u32| json!({"name": "polarisTells", "payload": format!("{{\"marks\":{{\"at\":[10,20,30,40],\"n\":{n}}}}}")});
    assert!(other.event("Runtime.bindingCalled", told(1)).is_empty(), "nobody asked for them");
    assert!(other.talk.mark(1, Some(json!({"tool": "select"}))));
    let line = &other.lines()[0]["params"];
    assert_eq!((line["contextId"].as_i64(), line["expression"].as_str()), (Some(7), Some("polarisMark({\"tool\":\"select\"})")));
    assert_eq!(other.event("Runtime.bindingCalled", told(1)), [News::Marks(Some([10.0, 20.0, 30.0, 40.0]), 1)]);

    // Three questions, one answer. Then the marks go.
    other.talk.take_marks(1);
    let asked = other.lines();
    assert_eq!(methods(&asked), ["Runtime.evaluate", "Runtime.evaluate", "Page.captureScreenshot"]);
    let part = json!({"tag": "button", "name": "button#save", "selector": "#save", "html": "<button id=\"save\">\n  Save</button>", "styles": ["color: red"]});
    let answers = [
        json!({"result": {"value": {"url": "http://localhost:3000/", "title": "Harbor", "at": [10, 20, 30, 40], "areas": 0, "lines": 0, "parts": [part]}}}),
        json!({"result": {"value": [{"n": 0, "name": "SaveButton", "file": "src/Save.tsx", "line": 4, "column": 7}, {"n": 9, "name": "Nobody"}]}}),
        json!({"data": "aGk="}),
    ];
    let mut news = vec![];
    for (line, result) in asked.iter().zip(answers) {
        news.extend(other.talk.hear(json!({"id": line["id"], "result": result})));
    }
    // It is told when they are gone, not before.
    let goes = other.lines();
    assert!(news.is_empty() && goes.len() == 1 && goes[0]["params"]["expression"] == "polarisMark(null)", "{news:?}");
    let mut news = other.talk.hear(json!({"id": goes[0]["id"], "result": {}}));
    let Some((1, News::Marked(Some(marked)))) = news.pop() else { panic!("{news:?}") };
    assert!(news.is_empty() && marked.picture == b"hi");
    assert_eq!((marked.parts[0].component.as_str(), marked.parts[0].source.as_str()), ("SaveButton", "src/Save.tsx:4:7"));
    let quote = marked.quote(" Wider,\nplease ");
    let whole = "<preview_annotation>\nPage: http://localhost:3000/\nTitle: Harbor\nComment: Wider,\n  please\nTargets: button#save\n<element_context>\n- <SaveButton>:\n  selector: #save\n  source: src/Save.tsx:4:7\n  html:\n    <button id=\"save\">\n      Save</button>\n  styles:\n    color: red\n</element_context>\n</preview_annotation>";
    assert_eq!(String::from(quote), whole);
    let some = Marked { parts: vec![Part::default(), Part::default()], areas: 1, lines: 2, ..Marked::default() };
    assert_eq!(some.quote("").lines.unwrap().range, "2 selected elements, 1 marked region, 2 drawings");

    // The page goes somewhere else.
    other.talk.mark(1, Some(json!({"tool": "draw"})));
    other.talk.take_marks(1);
    let asked = other.lines();
    assert_eq!(other.event("Runtime.executionContextsCleared", json!({})), [News::Unmarked]);
    assert!(other.event("Runtime.executionContextsCleared", json!({})).is_empty());
    // What was asked before is answered all the same.
    let last = asked.last().unwrap();
    assert_eq!(other.talk.hear(json!({"id": last["id"], "error": {"message": "gone"}})), [(1, News::Marked(None))]);
    assert!(other.lines().is_empty());
}

#[test]
fn a_picture_shows_what_was_marked_with_some_of_the_page_around_it() {
    let at = |at: [f32; 4]| Marked { at, ..Marked::default() };
    assert_eq!(at([100.0, 50.0, 40.0, 20.0]).cut((800, 600), 1.0), [76, 26, 88, 68]);
    assert_eq!(at([100.0, 50.0, 40.0, 20.0]).cut((1600, 1200), 2.0), [152, 52, 176, 136]);
    // Not beyond the picture, also of what was scrolled out of it.
    assert_eq!(at([-10.0, 590.0, 2000.0, 40.0]).cut((800, 600), 1.0), [0, 566, 800, 34]);
    assert_eq!(at([900.0, -300.0, 10.0, 10.0]).cut((800, 600), 1.0), [799, 0, 1, 1]);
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
<script>document.querySelector('button').__reactFiber$x={type:'button',_debugSource:{fileName:'src/Press.tsx',lineNumber:4,columnNumber:7},return:{type:function PressButton(){}}}</script>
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
        let mut others = vec![];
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
                    if !matches!(n, News::Picture(_) | News::Shot(_)) {
                        others.push(n);
                    }
                }
                Err(_) => panic!("{what} did not happen, but {others:?}"),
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
    // Parts of it are pointed at. The page hears nothing of that: its button is not pressed.
    browser.mark(1, Some(Tool::Select), "rgb(0, 128, 96)", "white");
    wait("the first tool", &mut |n| *n == News::Pointer("crosshair".into()));
    click(100.0, 50.0);
    wait("a button that is marked", &mut |n| *n == News::Marks(Some([0.0, 0.0, 200.0, 100.0]), 1));
    browser.mark(1, Some(Tool::Area), "rgb(0, 128, 96)", "white");
    wait("the second tool", &mut |n| *n == News::Pointer("crosshair".into()));
    for (does, x, y) in [(Mouse::Moved, 230.0, 180.0), (Mouse::Pressed(Button::Left, 1), 230.0, 180.0), (Mouse::Moved, 330.0, 230.0), (Mouse::Released(Button::Left, 1), 330.0, 230.0)] {
        browser.mouse(1, does, (x * 1.5, y * 1.5), Held::default());
    }
    wait("a place that is marked", &mut |n| *n == News::Marks(Some([0.0, 0.0, 330.0, 230.0]), 2));
    browser.take_marks(1);
    let mut marked = None;
    wait("what was marked", &mut |n| {
        if let News::Marked(m) = n {
            marked = m.clone();
        }
        marked.is_some()
    });
    let marked = marked.unwrap();
    assert_eq!((marked.parts.len(), marked.areas, marked.lines, marked.title.as_str(), marked.at), (1, 1, 0, "ab \u{fc}", [0.0, 0.0, 330.0, 230.0]));
    let part = &marked.parts[0];
    assert_eq!((part.selector.as_str(), part.component.as_str(), part.source.as_str()), ("button:nth-of-type(1)", "PressButton", "src/Press.tsx:4:7"));
    assert!(part.html.starts_with("<button style=") && !part.html.contains("data-polaris") && part.styles.contains(&"width: 200px".to_owned()), "{part:?}");
    assert!(marked.picture.starts_with(b"\x89PNG"));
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

/// A page of this computer's own, at the address that comes back.
fn served(page: String) -> String {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    std::thread::spawn(move || {
        // Browsers open more connections than they use at once: none may keep the others waiting.
        for mut stream in server.incoming().flatten() {
            let page = page.clone();
            std::thread::spawn(move || {
                let mut ask = [0; 4096];
                let _ = stream.read(&mut ask);
                let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}", page.len());
            });
        }
    });
    format!("http://127.0.0.1:{port}/")
}

/// Once it is said what was marked, a press is the page's again: also when the page is so busy that
/// the press and the word that the marks are to go wait for it side by side.
#[test]
#[ignore = "starts a browser"]
fn a_browser_of_this_computer_is_rid_of_marks_when_it_tells_them() {
    let Some(program) = find() else { return eprintln!("there is no browser here") };
    let page = r#"<!doctype html><title>Busy</title><body style="margin:0"><button style="width:400px;height:300px" onclick="document.title='Pressed '+ ++n">Press</button><script>
let n=0;setInterval(()=>{const from=performance.now();while(performance.now()-from<90);},100)</script>"#;
    let profile = std::env::temp_dir().join(format!("polaris-browser-marks-{}", std::process::id()));
    let (news, told) = mpsc::channel();
    let browser = Browser::start(&program, &profile, move |tab, n| drop(news.send((tab, n)))).unwrap();
    let wait = |what: &str, is: &mut dyn FnMut(&News) -> bool| {
        let end = Instant::now() + Duration::from_secs(10);
        while !is(&told.recv_timeout(end.saturating_duration_since(Instant::now())).unwrap_or_else(|_| panic!("{what} did not happen")).1) {}
    };
    browser.open(1, &served(page.to_owned()), VIEW);
    browser.show(1, true);
    wait("the page", &mut |n| matches!(n, News::Place(p) if p.title == "Busy"));
    for round in 1..=6 {
        browser.mark(1, Some(Tool::Area), "teal", "white");
        wait("the tool", &mut |n| *n == News::Pointer("crosshair".into()));
        browser.take_marks(1);
        wait("what was marked", &mut |n| matches!(n, News::Marked(Some(_))));
        for does in [Mouse::Moved, Mouse::Pressed(Button::Left, 1), Mouse::Released(Button::Left, 1)] {
            browser.mouse(1, does, (150.0, 150.0), Held::default());
        }
        let title = format!("Pressed {round}");
        wait(&title, &mut |n| matches!(n, News::Place(p) if p.title == title));
    }
    browser.end();
    let _ = std::fs::remove_dir_all(&profile);
}

/// A browser leaves out the pictures of what happens while two are on their way. What a page looks
/// like in the end is to be seen all the same.
#[test]
#[ignore = "starts a browser"]
fn a_browser_of_this_computer_shows_how_a_page_ends_up() {
    let Some(program) = find() else { return eprintln!("there is no browser here") };
    // Noise makes large pictures. At the end the page is empty, and its picture tiny.
    let page = r#"<!doctype html><title>Noise</title><body style="margin:0"><canvas width="1000" height="700"></canvas><script>
const c=document.querySelector('canvas').getContext('2d'),d=c.createImageData(1000,700),w=new Uint32Array(d.data.buffer);
let n=0;onclick=()=>{n=20;const step=()=>{if(--n>0){let s=n*7919+1;for(let i=0;i<w.length;i++){s=s*1664525+1013904223|0;w[i]=s|0xff000000}c.putImageData(d,0,0);setTimeout(step,8)}else c.clearRect(0,0,1000,700)};step()}</script>"#;
    let profile = std::env::temp_dir().join(format!("polaris-browser-end-{}", std::process::id()));
    let (news, told) = mpsc::channel();
    let browser = Browser::start(&program, &profile, move |tab, n| drop(news.send((tab, n)))).unwrap();
    browser.open(1, &served(page.to_owned()), View::filling((1000, 700), 1.0));
    browser.show(1, true);
    // The size of the last picture. After a small one there is to be none for a while. A large one
    // is not the last, but the next can take its time where several browsers are at work.
    let last = || {
        let (mut size, mut wait) = (0, Duration::from_secs(40));
        while let Ok((_, n)) = told.recv_timeout(wait) {
            if let News::Picture(png) = n {
                (size, wait) = (png.len(), if png.len() < 40_000 { Duration::from_millis(900) } else { Duration::from_secs(10) });
            }
        }
        size
    };
    let empty = last();
    assert!((1..40_000).contains(&empty), "the page is empty, but its picture has {empty} bytes");
    let ends: Vec<usize> = (0..10)
        .map(|_| {
            for does in [Mouse::Moved, Mouse::Pressed(Button::Left, 1), Mouse::Released(Button::Left, 1)] {
                browser.mouse(1, does, (300.0, 300.0), Held::default());
            }
            last()
        })
        .collect();
    browser.end();
    let _ = std::fs::remove_dir_all(&profile);
    assert!(ends.iter().all(|size| (1..40_000).contains(size)), "{ends:?}");
}

/// What is said to the page that makes a video, of all that was said.
fn film_words(lines: &[Value]) -> Vec<Value> {
    lines.iter().filter(|l| l["method"] == "Runtime.callFunctionOn").flat_map(|l| l["params"]["arguments"][0]["value"].as_array().unwrap().clone()).collect()
}

#[test]
fn a_page_that_is_recorded_hands_its_pictures_to_one_that_makes_the_video() {
    let dir = std::env::temp_dir().join(format!("polaris-recording-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut other = Other::with_a_page();
    let how = Recording { keys: true, presses: true, ..Recording::default() };
    assert!(other.talk.record(1, dir.join("localhost-7"), how, "teal") && !other.talk.record(1, dir.join("again"), how, "teal") && !other.talk.record(2, dir.join("none"), how, "teal"));
    let (said, news) = other.answer_all();
    assert!(news.is_empty());
    let made = ["Target.createTarget", "Target.attachToTarget", "Runtime.enable", "Runtime.addBinding", "Emulation.setFocusEmulationEnabled", "Runtime.evaluate"];
    // The page's pictures begin anew, so that there is one of how it looks now.
    assert_eq!(methods(&said), [&made[..], &["Page.stopScreencast", "Page.startScreencast"]].concat());
    assert!(said[5]["sessionId"] == "line to T2" && said[5]["params"]["expression"].as_str().unwrap().ends_with("(600,450,30,\"teal\")"));

    // It is told one thing after the other. Of what comes meanwhile the newest picture counts.
    let frame = |data: &str| json!({"data": data, "sessionId": 1});
    assert_eq!(other.event("Page.screencastFrame", frame("AAAA")).len(), 1);
    let first = other.lines();
    assert_eq!((film_words(&first), first[0]["params"]["objectId"].as_str(), first[0]["sessionId"].as_str()), (vec![json!({"png": "AAAA", "dots": 1.5})], Some("maker"), Some("line to T2")));
    other.event("Page.screencastFrame", frame("BBBB"));
    for x in [3.0, 6.0, 9.0] {
        other.talk.mouse(1, Mouse::Moved, (x, 3.0), Held::default());
    }
    other.event("Page.screencastFrame", frame("CCCC"));
    other.talk.mouse(1, Mouse::Pressed(Button::Left, 1), (9.0, 3.0), Held::default());
    assert!(film_words(&other.lines()).is_empty());
    other.answer(&first[0]);
    let told = other.lines();
    assert_eq!(film_words(&told), [json!({"at": [9.0, 3.0]}), json!({"png": "CCCC", "dots": 1.5}), json!({"at": [9.0, 3.0], "down": true})]);
    other.answer(&told[0]);

    // A key is only shown once the page says that nothing secret is typed.
    let key = |down: bool| Key { down, key: "s".into(), held: Held { ctrl: true, ..Held::default() }, ..Key::default() };
    let label = if cfg!(target_os = "macos") { "\u{2303}S" } else { "Ctrl + S" };
    for (secret, shown) in [(json!(false), json!({"key": label, "held": true})), (json!(true), json!({"key": null})), (Value::Null, json!({"key": null}))] {
        other.talk.key(1, key(true));
        let asked = other.lines();
        assert_eq!(methods(&asked), ["Runtime.evaluate", "Input.dispatchKeyEvent"]);
        other.talk.hear(json!({"id": asked[0]["id"], "result": {"result": {"value": secret}}}));
        let told = other.lines();
        assert_eq!(film_words(&told), [shown]);
        other.answer(&told[0]);
    }
    other.talk.key(1, key(false));
    let told = other.lines();
    assert_eq!(film_words(&told), [json!({"up": true})]);
    other.answer(&told[0]);

    // It goes on while nobody looks at the page.
    other.talk.show(1, false);
    assert_eq!(methods(&other.lines()), ["Page.stopScreencast", "Page.startScreencast"]);
    // The video comes in parts, and is over once its page says so.
    let says = |other: &mut Other, what: Value| other.talk.hear(json!({"method": "Runtime.bindingCalled", "sessionId": "line to T2", "params": {"name": "polarisRecords", "payload": what.to_string()}}));
    assert!(says(&mut other, json!({"kind": "mp4", "part": "cG9sYQ=="})).is_empty());
    other.talk.end_record(1);
    other.talk.end_record(1);
    assert_eq!(film_words(&other.lines()), [json!({"end": true})]);
    assert!(says(&mut other, json!({"kind": "mp4", "part": "cmlz"})).is_empty());
    let file = dir.join("localhost-7.mp4");
    assert_eq!(says(&mut other, json!({"over": true})), [(1, News::Recorded(Some(file.clone()), None))]);
    assert_eq!((std::fs::read(&file).unwrap(), methods(&other.lines())), (b"polaris".to_vec(), vec!["Target.closeTarget", "Page.stopScreencast"]));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_recording_that_breaks_off_leaves_what_there_is_of_it() {
    let dir = std::env::temp_dir().join(format!("polaris-recording-broken-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let why = |news: Vec<(Tab, News)>| match news.into_iter().next() {
        Some((1, News::Recorded(file, why))) => (file, why.unwrap_or_default()),
        other => panic!("{other:?}"),
    };
    let part = |other: &mut Other| other.talk.hear(json!({"method": "Runtime.bindingCalled", "sessionId": "line to T2", "params": {"name": "polarisRecords", "payload": "{\"kind\":\"webm\",\"part\":\"cG9sYXJpcw==\"}"}}));
    // The browser cannot make videos.
    let mut other = Other::with_a_page();
    other.talk.record(1, dir.join("one"), Recording::default(), "teal");
    for _ in 0..2 {
        let line = other.lines().remove(0);
        other.answer(&line);
    }
    let make = other.lines().pop().unwrap();
    let thrown = json!({"id": make["id"], "result": {"result": {"objectId": "an error"}, "exceptionDetails": {"exception": {"description": "Error: This browser does not make videos.\n    at <anonymous>:3:16"}}}});
    assert_eq!(why(other.talk.hear(thrown)), (None, "This browser does not make videos.".into()));
    assert_eq!((methods(&other.lines()), other.talk.films.len()), (vec!["Target.closeTarget"], 0));
    // The page goes before there was anything to see, or while it is recorded.
    other.talk.record(1, dir.join("two"), Recording::default(), "teal");
    assert_eq!(why(other.talk.hear(json!({"method": "Target.targetDestroyed", "params": {"targetId": "T1"}}))).1, "The page was closed.");
    let mut other = Other::with_a_page();
    other.talk.record(1, dir.join("three"), Recording::default(), "teal");
    other.answer_all();
    other.event("Page.screencastFrame", json!({"data": "AAAA", "sessionId": 1}));
    let line = other.lines().remove(0);
    other.answer(&line);
    assert_eq!(other.talk.hear(json!({"method": "Target.targetDestroyed", "params": {"targetId": "T1"}})), [(1, News::Closed)]);
    assert_eq!(film_words(&other.lines()), [json!({"end": true})]);
    // The browser ends in the middle of it, or loses the page that makes the video.
    part(&mut other);
    let file = dir.join("three.webm");
    assert_eq!(why(other.talk.films_left()), (Some(file.clone()), "The browser ended.".into()));
    assert_eq!(std::fs::read(&file).unwrap(), b"polaris");
    let mut other = Other::with_a_page();
    other.talk.record(1, dir.join("three"), Recording::default(), "teal");
    other.answer_all();
    part(&mut other);
    let gone = other.talk.hear(json!({"method": "Target.targetCrashed", "params": {"targetId": "T2"}}));
    assert_eq!(why(gone), (Some(dir.join("three (2).webm")), "The browser closed the page that makes the video.".into()));
    let _ = std::fs::remove_dir_all(dir);
}

/// What comes of a recording is a video that the browser itself can play.
#[test]
#[ignore = "starts a browser"]
fn a_browser_of_this_computer_records_a_page() {
    let Some(program) = find() else { return eprintln!("there is no browser here") };
    let dir = std::env::temp_dir().join(format!("polaris-browser-film-{}", std::process::id()));
    let (news, told) = mpsc::channel();
    let browser = Browser::start(&program, &dir.join("profile"), move |tab, n| drop(news.send((tab, n)))).unwrap();
    let wait = |what: &str, is: &mut dyn FnMut(&News) -> bool| {
        let until = Instant::now() + Duration::from_secs(40);
        while let Ok((_, n)) = told.recv_timeout(until.saturating_duration_since(Instant::now())) {
            if is(&n) {
                return;
            }
        }
        panic!("{what} did not come");
    };
    let recorded = |wait: &dyn Fn(&str, &mut dyn FnMut(&News) -> bool)| {
        let mut file = None;
        wait("the video", &mut |n| {
            if let News::Recorded(there, why) = n {
                assert_eq!(*why, None);
                file.clone_from(there);
            }
            matches!(n, News::Recorded(..))
        });
        file.expect("there is a file")
    };
    // How large its file is once the first part is in it. That one ends after two seconds, and on a
    // busy machine it begins late.
    let begun = |name: &str| {
        let until = Instant::now() + Duration::from_secs(40);
        while Instant::now() < until {
            let sizes = ["mp4", "webm"].map(|kind| std::fs::metadata(dir.join(name).with_extension(kind)).map_or(0, |file| file.len()));
            if let Some(size) = sizes.into_iter().find(|size| *size > 0) {
                return size;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{name} did not begin");
    };
    // Red at first, and green once it is pressed.
    let page = "<!doctype html><title>Red</title><body style='margin:0;background:red'><script>onclick=()=>{document.body.style.background='lime';document.title='Green'}</script>";
    browser.open(1, &served(page.to_owned()), View::filling((801, 601), 1.0));
    browser.show(1, true);
    wait("the page", &mut |n| matches!(n, News::Place(p) if p.title == "Red"));
    let start = Instant::now();
    assert!(browser.record(1, dir.join("colors"), Recording { presses: true, ..Recording::default() }, "blue"));
    begun("colors");
    // On a slow machine there is no more than a moment in that part. Red has to be there for a while.
    std::thread::sleep(Duration::from_millis(700));
    for does in [Mouse::Moved, Mouse::Pressed(Button::Left, 1), Mouse::Released(Button::Left, 1)] {
        browser.mouse(1, does, (300.0, 300.0), Held::default());
    }
    wait("the press", &mut |n| matches!(n, News::Place(p) if p.title == "Green"));
    let pressed = start.elapsed().as_secs_f64();
    std::thread::sleep(Duration::from_millis(1500));
    browser.end_recording(1);
    let took = start.elapsed().as_secs_f64();
    let file = recorded(&wait);
    // How large it is, the color of a corner at its beginning and at its end, for how long it had
    // the last one, and how long it is. A frame can be shown a little later than the browser says.
    let kind = file.extension().unwrap().to_string_lossy().into_owned();
    let play = r#"<!doctype html><title>…</title><video muted preload="auto"></video><script>
const v=document.querySelector('video'),at=t=>new Promise(done=>{v.onseeked=()=>{v.requestVideoFrameCallback(done);setTimeout(done,400)};v.currentTime=t});
const color=()=>{const c=document.createElement('canvas').getContext('2d',{willReadFrequently:true});c.drawImage(v,0,0,300,150);const [r,g]=c.getImageData(280,140,1,1).data;return r>150&&g<100?'red':g>150&&r<100?'green':'other-'+r+'-'+g};
v.onerror=()=>document.title='no video: '+v.error.message;
v.onloadeddata=async()=>{v.onloadeddata=null;await at(1e6);const end=v.duration<1e5?v.duration:v.currentTime;let from=.2,to=end-.05;await at(from);const first=color();await at(to);const last=color();
for(let i=0;i<7;i++){const half=(from+to)/2;await at(half);if(color()===last)to=half;else from=half}
document.title=[v.videoWidth,v.videoHeight,first,last,(end-to).toFixed(2),end.toFixed(2)].join(' ')};
v.src='data:video/KIND;base64,DATA'</script>"#;
    let play = play.replace("KIND", &kind).replace("DATA", &crate::attachment::base64(&std::fs::read(&file).unwrap()));
    browser.open(2, &served(play), View::filling((801, 601), 1.0));
    browser.show(2, true);
    let mut seen = String::new();
    wait("what the video shows", &mut |n| {
        if let News::Place(p) = n {
            seen.clone_from(&p.title);
        }
        seen.contains(' ')
    });
    let looks: Vec<&str> = seen.split(' ').collect();
    let [length, green] = [5, 4].map(|n| looks[n].parse::<f64>().unwrap());
    let about = format!("a video of {length} s, made in {took:.2} s, pressed after {pressed:.2} s, the last color for {green} s: {seen}");
    eprintln!("{about}");
    assert_eq!(looks[..4], ["800", "600", "red", "green"], "{about}, {}", file.display());
    // The second and a half after the press is there to its end.
    assert!((1.0..2.6).contains(&green) && length > 2.0 && length < took + 1.5, "{about}, {}", file.display());
    // One that is still made when the browser is to end is finished first, also of a page out of sight.
    browser.show(1, false);
    assert!(browser.record(1, dir.join("more"), Recording::default(), "blue"));
    let before = begun("more");
    browser.end();
    let file = recorded(&wait);
    assert!(file.with_extension("") == dir.join("more") && std::fs::metadata(&file).unwrap().len() > before);
    let _ = std::fs::remove_dir_all(dir);
}
