//! A recording of a page. The browser makes the video itself, with what it has for recording
//! calls: beside the page it gets an empty one of Polaris's own ([`MAKER`]), which is handed the
//! pictures that are taken of the page, draws the pointer over them, and gives the video back in
//! parts. They go into the file as they come, so what was recorded so far is there even when the
//! browser breaks off.

use super::{Browser, Key, Mouse, News, Page, Tab, Talk, Then, unbase64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long the browser may take to finish its videos when it is asked to end.
const FINISH: Duration = Duration::from_secs(3);

/// How pages are recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recording {
    /// Pictures a second, at the most.
    pub rate: u32,
    /// Keys that are pressed are written under the page, and presses of the mouse get a ring.
    pub keys: bool,
    pub presses: bool,
}

impl Recording {
    pub const RATES: [u32; 2] = [30, 60];

    pub(crate) fn is_default(&self) -> bool {
        *self == Recording::default()
    }
}

impl Default for Recording {
    fn default() -> Recording {
        Recording { rate: Recording::RATES[0], keys: false, presses: false }
    }
}

/// A page that is recorded, and the one that makes the video of it.
#[derive(Default)]
pub(super) struct Film {
    how: Recording,
    /// The color of the rings, as CSS has it.
    ink: String,
    /// Where the video goes. Until its first part is there: without the ending for its kind.
    path: PathBuf,
    file: Option<File>,
    /// The page that makes it, the line to that one, and the function there that is told things.
    target: String,
    session: String,
    maker: String,
    /// What it is told next, and whether it is still at what it was told last.
    next: Vec<Value>,
    busy: bool,
    /// It got a picture; and it is to end.
    begun: bool,
    ends: bool,
    /// A key is down.
    held: bool,
}

impl Film {
    fn write(&mut self, part: &[u8], kind: &str) -> std::io::Result<()> {
        let file = match &mut self.file {
            Some(file) => file,
            none => {
                let (dir, name) = (self.path.parent().unwrap_or(&self.path), self.path.file_name().unwrap_or_default().to_string_lossy());
                std::fs::create_dir_all(dir)?;
                self.path = crate::platform::free_name(dir, &format!("{name}.{kind}"));
                none.insert(File::create_new(&self.path)?)
            }
        };
        file.write_all(part)
    }
}

/// How far the page that makes a video is.
pub(super) enum Step {
    Made,
    Attached,
    Ready,
    Told,
    /// Whether this key can be shown.
    Key(String),
}

/// How large the video of a page is. Encoders want even sides, and what they manage while it
/// happens has its end.
fn size((width, height): (u32, u32)) -> (u32, u32) {
    const MOST: f32 = 2_800_000.0;
    let by = (MOST / (width as f32 * height as f32)).sqrt().min(1.0);
    let even = |side: u32| (((side as f32 * by) as u32) & !1).max(16);
    (even(width), even(height))
}

/// A key and what is held with it, for people to read: "Ctrl + S", "⇧⌘S" on a Mac.
fn label(key: &Key, mac: bool) -> Option<String> {
    let held = [(key.held.ctrl, "Control", "\u{2303}", "Ctrl"), (key.held.alt, "Alt", "\u{2325}", "Alt"), (key.held.shift, "Shift", "\u{21e7}", "Shift"), (key.held.meta, "Meta", "\u{2318}", "Win")];
    let mut parts: Vec<String> = held.iter().filter(|(down, name, ..)| *down || key.key == *name).map(|(.., apple, other)| (if mac { *apple } else { *other }).to_owned()).collect();
    if !held.iter().any(|(_, name, ..)| key.key == *name) {
        parts.push(match key.key.as_str() {
            "" | "Dead" | "Process" | "Unidentified" => return None,
            "Enter" => "\u{21b5}".into(),
            "Tab" => "\u{21e5}".into(),
            "Backspace" => "\u{232b}".into(),
            "Delete" => "\u{2326}".into(),
            "Escape" => "Esc".into(),
            "ArrowUp" => "\u{2191}".into(),
            "ArrowDown" => "\u{2193}".into(),
            "ArrowLeft" => "\u{2190}".into(),
            "ArrowRight" => "\u{2192}".into(),
            " " => "Space".into(),
            one if one.chars().count() == 1 => one.to_uppercase(),
            name => name.to_owned(),
        });
    }
    Some(parts.join(if mac { "" } else { " + " }))
}

impl Talk {
    /// Whether pictures are taken of a page: it is looked at, or recorded.
    pub(super) fn is_taken(&self, tab: Tab) -> bool {
        self.pages.get(&tab).is_some_and(|page| page.is_there() && (page.shown || self.films.contains_key(&tab)))
    }

    pub(super) fn record(&mut self, tab: Tab, to: PathBuf, how: Recording, ink: &str) -> bool {
        if self.films.contains_key(&tab) || !self.pages.get(&tab).is_some_and(Page::is_there) {
            return false;
        }
        self.films.insert(tab, Film { how, ink: ink.to_owned(), path: to, ..Film::default() });
        self.say("", tab, "Target.createTarget", json!({"url": "about:blank", "newWindow": true}), Then::Film(Step::Made));
        true
    }

    /// Ends the recording of a page. Its last part is still to come.
    pub(super) fn end_record(&mut self, tab: Tab) {
        let Some(film) = self.films.get_mut(&tab) else { return };
        // One that has no picture yet ends with its first.
        if !std::mem::replace(&mut film.ends, true) && film.begun {
            self.film(tab, json!({"end": true}));
        }
    }

    /// The page that is recorded is gone.
    pub(super) fn film_left(&mut self, tab: Tab) -> Vec<(Tab, News)> {
        if self.films.get(&tab).is_some_and(|film| !film.begun) {
            return self.film_over(tab, Some("The page was closed."));
        }
        self.end_record(tab);
        Vec::new()
    }

    /// The browser is gone: what is there of its videos is all there will be.
    pub(super) fn films_left(&mut self) -> Vec<(Tab, News)> {
        let tabs: Vec<Tab> = self.films.keys().copied().collect();
        tabs.into_iter().flat_map(|tab| self.film_over(tab, Some("The browser ended."))).collect()
    }

    fn film_over(&mut self, tab: Tab, why: Option<&str>) -> Vec<(Tab, News)> {
        let Some(film) = self.films.remove(&tab) else { return Vec::new() };
        if !film.target.is_empty() {
            self.say("", 0, "Target.closeTarget", json!({"targetId": film.target}), Then::Nothing);
        }
        if self.pages.get(&tab).is_some_and(Page::is_there) && !self.is_taken(tab) {
            self.pictures(tab, false);
        }
        let file = film.file.is_some().then_some(film.path);
        let why = why.or(file.is_none().then_some("There was nothing to record."));
        vec![(tab, News::Recorded(file, why.map(str::to_owned)))]
    }

    /// The page that makes videos, by what the browser calls it (`target`) or the line to it.
    pub(super) fn film_of(&self, target: &str, session: &str) -> Option<Tab> {
        let is = |film: &Film| !target.is_empty() && film.target == target || !session.is_empty() && film.session == session;
        self.films.iter().find(|(_, film)| is(film)).map(|(&tab, _)| tab)
    }

    /// That page is gone, by itself.
    pub(super) fn film_gone(&mut self, tab: Tab) -> Vec<(Tab, News)> {
        if let Some(film) = self.films.get_mut(&tab) {
            film.target.clear();
        }
        self.film_over(tab, Some("The browser closed the page that makes the video."))
    }

    /// An answer that has to do with a recording.
    pub(super) fn film_answered(&mut self, tab: Tab, step: Step, m: &Value) -> Vec<(Tab, News)> {
        let r = &m["result"];
        let words = |v: &Value| v.as_str().filter(|v| !v.is_empty()).map(str::to_owned);
        let failure = m["error"]["message"].as_str().or(r["exceptionDetails"]["exception"]["description"].as_str());
        let failure = failure.map_or("The browser does not make videos.", |why| why.lines().next().unwrap_or_default().trim_start_matches("Error: "));
        let view = self.pages.get(&tab).map(|page| page.view).unwrap_or_default();
        let Some(film) = self.films.get_mut(&tab) else {
            // It was over before that page was there.
            if let (Step::Made, Some(target)) = (step, words(&r["targetId"])) {
                self.say("", 0, "Target.closeTarget", json!({"targetId": target}), Then::Nothing);
            }
            return Vec::new();
        };
        match step {
            Step::Made => {
                let Some(target) = words(&r["targetId"]) else { return self.film_over(tab, Some(failure)) };
                film.target.clone_from(&target);
                self.say("", tab, "Target.attachToTarget", json!({"targetId": target, "flatten": true}), Then::Film(Step::Attached));
            }
            Step::Attached => {
                let Some(line) = words(&r["sessionId"]) else { return self.film_over(tab, Some(failure)) };
                film.session.clone_from(&line);
                let (width, height) = size(view.pixels);
                let make = format!("({MAKER})({width},{height},{},{})", film.how.rate, Value::from(film.ink.as_str()));
                self.say(&line, tab, "Runtime.enable", json!({}), Then::Nothing);
                self.say(&line, tab, "Runtime.addBinding", json!({"name": "polarisRecords"}), Then::Nothing);
                self.say(&line, tab, "Emulation.setFocusEmulationEnabled", json!({"enabled": true}), Then::Nothing);
                self.say(&line, tab, "Runtime.evaluate", json!({"expression": make, "awaitPromise": true}), Then::Film(Step::Ready));
            }
            Step::Ready => {
                let Some(maker) = words(&r["result"]["objectId"]).filter(|_| r["exceptionDetails"].is_null()) else { return self.film_over(tab, Some(failure)) };
                film.maker = maker;
                // It begins with how the page looks now.
                self.renew(tab);
            }
            Step::Told => {
                film.busy = false;
                self.film_on(tab);
            }
            Step::Key(label) => {
                let word = if r["result"]["value"] == false { json!({"key": label, "held": film.held}) } else { json!({"key": null}) };
                self.film(tab, word);
            }
        }
        Vec::new()
    }

    /// The page that makes the video of this one has something to say.
    pub(super) fn film_says(&mut self, tab: Tab, p: &Value) -> Vec<(Tab, News)> {
        let said: Value = p["payload"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        let Some(film) = self.films.get_mut(&tab) else { return Vec::new() };
        if let Some(part) = said["part"].as_str().and_then(unbase64) {
            let kind = if said["kind"] == "webm" { "webm" } else { "mp4" };
            return film.write(&part, kind).map_or_else(|why| self.film_over(tab, Some(&why.to_string())), |()| Vec::new());
        }
        match said["failed"].as_str() {
            Some(why) => self.film_over(tab, Some(why)),
            None if said["over"] == true => self.film_over(tab, None),
            None => Vec::new(),
        }
    }

    /// A picture was taken of this page.
    pub(super) fn film_picture(&mut self, tab: Tab, png: &Value) {
        let Some(scale) = self.pages.get(&tab).map(|page| page.view.scale) else { return };
        let Some(film) = self.films.get_mut(&tab).filter(|film| !film.maker.is_empty()) else { return };
        // Only the newest one counts.
        film.next.retain(|word| word["png"].is_null());
        let ends = !std::mem::replace(&mut film.begun, true) && film.ends;
        self.film(tab, json!({"png": png, "dots": scale}));
        if ends {
            self.film(tab, json!({"end": true}));
        }
    }

    pub(super) fn film_mouse(&mut self, tab: Tab, does: Mouse, at: (f32, f32)) {
        let Some(film) = self.films.get_mut(&tab) else { return };
        let at = json!([at.0, at.1]);
        let word = match does {
            Mouse::Rolled(..) => return,
            Mouse::Left => json!({"at": null}),
            Mouse::Pressed(..) if film.how.presses => json!({"at": at, "down": true}),
            Mouse::Released(..) if film.how.presses => json!({"at": at, "down": false}),
            _ => json!({"at": at}),
        };
        // Of the places it only went through, the last one is enough.
        let through = |word: &Value| !word["at"].is_null() && word["down"].is_null();
        if through(&word) && film.next.last().is_some_and(through) {
            film.next.pop();
        }
        self.film(tab, word);
    }

    pub(super) fn film_key(&mut self, tab: Tab, key: &Key) {
        let beside = self.pages.get(&tab).and_then(|page| page.beside);
        let Some(film) = self.films.get_mut(&tab).filter(|film| film.how.keys && !key.again) else { return };
        film.held = key.down;
        if !key.down {
            return self.film(tab, json!({"up": true}));
        }
        let Some(label) = label(key, cfg!(target_os = "macos")) else { return };
        // Nothing of a password is shown.
        let mut ask = json!({"expression": SECRET, "returnByValue": true});
        if let Some(beside) = beside {
            ask["contextId"] = beside.into();
        }
        self.ask(tab, "Runtime.evaluate", ask, Then::Film(Step::Key(label)));
    }

    /// Tells the page that makes the video something, now or after what it is at.
    fn film(&mut self, tab: Tab, word: Value) {
        if let Some(film) = self.films.get_mut(&tab).filter(|film| !film.maker.is_empty()) {
            film.next.push(word);
            self.film_on(tab);
        }
    }

    fn film_on(&mut self, tab: Tab) {
        let Some(film) = self.films.get_mut(&tab).filter(|film| !film.busy && !film.next.is_empty()) else { return };
        film.busy = true;
        let told = json!([{"value": std::mem::take(&mut film.next)}]);
        let call = json!({"objectId": film.maker, "functionDeclaration": "function(words){return this(words)}", "arguments": told, "awaitPromise": true});
        let line = film.session.clone();
        self.say(&line, tab, "Runtime.callFunctionOn", call, Then::Film(Step::Told));
    }
}

impl Browser {
    /// Records the page from now on, also while nobody looks at it. `to`: the file, without the
    /// ending for its kind. `ink`: the color of what is drawn around presses. Says whether the
    /// page is there for it. [`News::Recorded`] comes when it is over.
    pub fn record(&self, tab: Tab, to: PathBuf, how: Recording, ink: &str) -> bool {
        self.with(|t| t.record(tab, to, how, ink))
    }

    pub fn end_recording(&self, tab: Tab) {
        self.with(|t| t.end_record(tab));
    }

    /// Lets the videos that are being made be finished, for a few seconds at the most.
    pub(super) fn finish(&self) {
        self.with(|t| t.films.keys().copied().collect::<Vec<_>>().into_iter().for_each(|tab| drop(t.film_left(tab))));
        let until = Instant::now() + FINISH;
        while Instant::now() < until && self.with(|t| !t.films.is_empty()) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Whether what is typed goes into a field for a password, or into one that cannot be told.
const SECRET: &str = "(()=>{let e=document.activeElement;while(e&&e.shadowRoot&&e.shadowRoot.activeElement)e=e.shadowRoot.activeElement;\
return !!e&&(e.tagName==='IFRAME'||e.tagName.includes('-')||(e.getAttribute('type')||'').toLowerCase()==='password')})()";

/// What makes the video, in a page of its own. It is given the video's size, the pictures a second
/// and the color of the rings, and gives back a function for words such as `{png, dots}`,
/// `{at: [x, y], down}`, `{key, held}` and `{end}`. A page at rest is drawn twice a second, and every
/// two seconds there is a picture that needs none before it: a browser gives the parts of an MP4 up
/// to such a one, and by them a player finds its way. When a video ends, a browser drops the
/// pictures its encoder still holds, on a Mac those of the last second: so the last one is written
/// on for half a second, and what is dropped is of those. The pointer is that of the Electron app.
const MAKER: &str = r#"async(width,height,rate,ink)=>{
const type=['video/mp4;codecs=avc1','video/mp4;codecs=avc1.640028','video/mp4;codecs=avc1.42e01e','video/webm;codecs=vp9','video/webm;codecs=vp8','video/webm'].find(t=>MediaRecorder.isTypeSupported(t));
if(!type)throw new Error('This browser does not make videos.');
const tell=w=>polarisRecords(JSON.stringify(w)),canvas=new OffscreenCanvas(width,height),c=canvas.getContext('2d',{alpha:false});
const track=new MediaStreamTrackGenerator({kind:'video'}),out=track.writable.getWriter();
const recorder=new MediaRecorder(new MediaStream([track]),{mimeType:type,videoKeyFrameIntervalDuration:2000,videoBitsPerSecond:Math.min(5e7,Math.max(2.5e6,width*height*rate*.05))});
const arrow=new Path2D('M1 1v18l4-4 4 8 3-1.5-4-8H15Z'),kind=type.includes('webm')?'webm':'mp4',over=new Promise(done=>recorder.onstop=done);
let told=Promise.resolve(),picture=null,dots=1,at=null,ring=null,key=null,anew=false,last=0;
recorder.onerror=e=>tell({failed:String(e.error&&e.error.message||'The video could not be made.')});
recorder.ondataavailable=e=>{if(e.data.size)told=told.then(()=>new Promise(done=>{const r=new FileReader();r.onload=()=>{tell({kind,part:r.result.slice(r.result.lastIndexOf(',')+1)});done()};r.onerror=done;r.readAsDataURL(e.data)}))};
const draw=now=>{
const k=Math.min(width/picture.width,height/picture.height),w=picture.width*k,h=picture.height*k,x=(width-w)/2,y=(height-h)/2,s=dots*k;
c.fillStyle='#000';c.fillRect(0,0,width,height);c.drawImage(picture,x,y,w,h);
if(at){c.save();c.translate(x+at[0]*k,y+at[1]*k);c.scale(s,s);c.strokeStyle='#fff';c.lineWidth=1.5;c.lineJoin='round';c.fill(arrow);c.stroke(arrow);c.restore()}
if(ring){const t=ring.up?(now-ring.up)/600:0;if(t<1){c.save();c.strokeStyle=c.fillStyle=ink;c.lineWidth=2*s;c.beginPath();c.arc(x+ring.at[0]*k,y+ring.at[1]*k,20*s*(1+t/2),0,7);
c.globalAlpha=.135*(1-t);c.fill();c.globalAlpha=.9*(1-t);c.stroke();c.restore()}else ring=null}
if(key&&key.until&&now>=key.until)key=null;
if(key){c.save();c.font=`500 ${26*s}px system-ui,sans-serif`;const wide=Math.min(width-32*s,c.measureText(key.words).width+36*s),high=54*s,top=height-24*s-high;
c.fillStyle='rgba(32,32,34,.86)';c.beginPath();c.roundRect((width-wide)/2,top,wide,high,14*s);c.fill();c.fillStyle='#fff';c.textAlign='center';c.textBaseline='middle';c.fillText(key.words,width/2,top+high/2,wide-24*s);c.restore()}};
const put=()=>{const now=performance.now();if(!picture||out.desiredSize<=0)return;draw(now);last=now;anew=false;out.write(new VideoFrame(canvas,{timestamp:Math.round(now*1e3)})).catch(()=>{})};
const beat=setInterval(()=>{const now=performance.now();if(anew||ring&&ring.up||key&&key.until&&now>=key.until||now-last>=500)put()},1000/rate);
recorder.start(1000);
return async words=>{for(const w of words){const now=performance.now();anew=true;
if(w.png){const next=await createImageBitmap(await(await fetch('data:image/png;base64,'+w.png)).blob());if(picture)picture.close();picture=next;dots=w.dots;anew=true}
if('at'in w){at=w.at;if(at&&'down'in w)ring=w.down?{at}:ring&&{at,up:now};else if(ring&&!ring.up)ring=at&&{at}}
if('key'in w)key=w.key&&{words:w.key,until:w.held?0:now+900};
if(w.up&&key&&!key.until)key.until=now+900;
if(w.end){clearInterval(beat);const rest=ms=>new Promise(done=>setTimeout(done,ms));
for(let i=0;i<16&&performance.now()<now+1000;i++){await Promise.race([out.ready,rest(500)]);put();await rest(33)}
recorder.stop();await over;await told;tell({over:true})}}}}"#;

#[cfg(test)]
mod tests {
    use super::super::Held;
    use super::*;

    #[test]
    fn a_video_has_even_sides_and_is_no_larger_than_can_be_made() {
        assert_eq!((size((901, 700)), size((640, 480)), size((3, 5))), ((900, 700), (640, 480), (16, 16)));
        let (width, height) = size((3000, 2400));
        assert!(width * height <= 2_800_000 && width.abs_diff(height * 5 / 4) <= 2 && (width, height) == (width & !1, height & !1), "{width}x{height}");
    }

    #[test]
    fn keys_are_written_as_people_read_them() {
        let key = |name: &str, held: Held| Key { key: name.into(), held, ..Key::default() };
        let (none, both) = (Held::default(), Held { ctrl: true, shift: true, ..Held::default() });
        assert_eq!((label(&key("s", both), false).as_deref(), label(&key("s", both), true).as_deref()), (Some("Ctrl + Shift + S"), Some("\u{2303}\u{21e7}S")));
        assert_eq!(["Enter", " ", "F5", "ArrowUp"].map(|name| label(&key(name, none), false).unwrap()), ["\u{21b5}", "Space", "F5", "\u{2191}"]);
        // One that is only held is named once, and what is still being composed not at all.
        assert_eq!((label(&key("Control", Held { ctrl: true, ..none }), false).as_deref(), label(&key("Dead", none), false)), (Some("Ctrl"), None));
    }
}
