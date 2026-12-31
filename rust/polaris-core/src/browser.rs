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

mod addresses;
mod marks;
mod recording;
mod still;
mod talk;

pub use addresses::*;
pub use marks::*;
pub use recording::*;
pub use talk::*;

/// A tab, by the number the window gave it. 0 is the browser itself.
pub type Tab = u32;

/// How long the browser may take to start: it can be a while on a computer with much to do.
const START: Duration = Duration::from_secs(30);
/// How long it may take to end before it is stopped.
const END: Duration = Duration::from_secs(5);
/// A page may copy something this long after a press on it, as in the browser itself.
const PRESSED: Duration = Duration::from_secs(5);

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
    /// Parts of the page are pointed at ([`Browser::mark`]): around what is marked so far (left,
    /// top, width, height; `None`: nothing is), and how many that are.
    Marks(Option<[f32; 4]>, usize),
    /// The page went, and what was marked on it.
    Unmarked,
    /// What [`Browser::take_marks`] asked for. `None`: the page did not say.
    Marked(Option<Box<Marked>>),
    /// The recording of the page is over ([`Browser::record`]): the file it is in, if there is one,
    /// and what went wrong.
    Recorded(Option<PathBuf>, Option<String>),
    /// The page wanted to save a file with this name. It was not let.
    Download(String),
    /// The page closed itself.
    Closed,
    /// The browser ended (tab 0).
    Ended,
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
        let still = still::watch(talk.clone());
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
                        if matches!(news, News::Picture(_)) {
                            let _ = still.send(tab);
                        }
                        tell(tab, news);
                    }
                    hearing.lock().unwrap().next_pictures();
                }
                line.clear();
            }
            let left = hearing.lock().unwrap().films_left();
            left.into_iter().for_each(|(tab, news)| tell(tab, news));
        });
        Browser { talk, over: None }
    }

    /// Ends it and waits until it is gone, for a few seconds at the most.
    pub fn end(mut self) {
        self.finish();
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
            t.film_left(tab);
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
mod tests;
