//! Polaris as a client of the X server behind a [`super::Screen`]: its window manager, its eyes
//! and its hands. Only the handful of requests that takes, as the X11 protocol writes them.

use super::{Act, HEIGHT, Look, WIDTH, Window};
use anyhow::{Context, Result, bail, ensure};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const COOKIE: &[u8] = b"MIT-MAGIC-COOKIE-1";
/// Between two looks at the screen while somebody watches, and while nobody does.
const FRAME: Duration = Duration::from_millis(80);
const REST: Duration = Duration::from_millis(500);
/// How long a look at the panel counts. The app draws itself again every 5 s at the latest.
const WATCHED: Duration = Duration::from_secs(8);
/// The server is stopped after this long without anything open on it.
const IDLE: Duration = Duration::from_secs(300);
const SHIFT: u32 = 0xffe1;

fn u16_at(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |b| u16::from_ne_bytes(b.try_into().unwrap()))
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |b| u32::from_ne_bytes(b.try_into().unwrap()))
}

/// A window of this size, centered and no larger than the screen: (x, y, width, height).
fn placed(w: u32, h: u32) -> [u32; 4] {
    let (w, h) = (w.clamp(1, WIDTH), h.clamp(1, HEIGHT));
    [(WIDTH - w) / 2, (HEIGHT - h) / 2, w, h]
}

pub struct Client {
    stream: UnixStream,
    sent: u16,
    events: VecDeque<[u8; 32]>,
    root: u32,
    /// The first id for what this client makes.
    #[cfg(test)]
    base: u32,
    /// The extension that moves the pointer and presses keys.
    xtest: u8,
    /// (WM_PROTOCOLS, WM_DELETE_WINDOW, _NET_WM_NAME)
    atoms: (u32, u32, u32),
    first_key: u8,
    /// The names of each key, `per_key` for each from `first_key` on.
    keys: Vec<u32>,
    per_key: usize,
}

impl Client {
    pub fn connect(socket: &Path, key: &[u8]) -> Result<Client> {
        let mut stream = UnixStream::connect(socket)?;
        stream.set_read_timeout(Some(Duration::from_secs(15)))?;
        let order = if cfg!(target_endian = "big") { b'B' } else { b'l' };
        let mut hello = vec![order, 0];
        for v in [11, 0, COOKIE.len() as u16, key.len() as u16, 0] {
            hello.extend(v.to_ne_bytes());
        }
        for part in [COOKIE, key] {
            hello.extend(part);
            hello.resize(hello.len().next_multiple_of(4), 0);
        }
        stream.write_all(&hello)?;
        let mut head = [0; 8];
        stream.read_exact(&mut head)?;
        let mut body = vec![0; u16_at(&head, 6) as usize * 4];
        stream.read_exact(&mut body)?;
        ensure!(head[0] == 1 && body.len() > 32, "the X server refused the connection");
        let vendor = (u16_at(&body, 16) as usize).next_multiple_of(4);
        let root = 32 + vendor + body[21] as usize * 8;
        let (first_key, last_key) = (body[26], body[27]);
        let mut c = Client {
            stream,
            sent: 0,
            events: VecDeque::new(),
            root: u32_at(&body, root),
            #[cfg(test)]
            base: u32_at(&body, 4),
            xtest: 0,
            atoms: (0, 0, 0),
            first_key,
            keys: vec![],
            per_key: 1,
        };
        let name = b"XTEST";
        let found = c.ask(98, 0, &[&(name.len() as u16).to_ne_bytes(), &[0, 0], name])?.context("no answer")?;
        ensure!(found[8] == 1, "the X server has no XTEST");
        c.xtest = found[9];
        c.atoms = (c.atom("WM_PROTOCOLS")?, c.atom("WM_DELETE_WINDOW")?, c.atom("_NET_WM_NAME")?);
        let map = c.ask(101, 0, &[&[first_key, last_key - first_key + 1, 0, 0]])?.context("no keys")?;
        c.per_key = (map[1] as usize).max(1);
        c.keys = map[32..].as_chunks::<4>().0.iter().map(|k| u32_at(k, 0)).collect();
        Ok(c)
    }

    fn send(&mut self, op: u8, detail: u8, parts: &[&[u8]]) -> Result<()> {
        let mut out = vec![op, detail, 0, 0];
        parts.iter().for_each(|p| out.extend(*p));
        out.resize(out.len().next_multiple_of(4), 0);
        let words = (out.len() / 4) as u16;
        out[2..4].copy_from_slice(&words.to_ne_bytes());
        self.stream.write_all(&out)?;
        self.sent = self.sent.wrapping_add(1);
        Ok(())
    }

    /// Sends a request and waits for its answer: `None` when the server says no (the window is
    /// gone, as a rule). Events that come in between are kept.
    fn ask(&mut self, op: u8, detail: u8, parts: &[&[u8]]) -> Result<Option<Vec<u8>>> {
        self.send(op, detail, parts)?;
        loop {
            let mut head = [0; 32];
            self.stream.read_exact(&mut head)?;
            let ours = u16_at(&head, 2) == self.sent;
            // An answer, or an event of an extension: these can be longer.
            if head[0] == 1 || head[0] & 0x7f == 35 {
                let mut all = head.to_vec();
                all.resize(32 + u32_at(&head, 4) as usize * 4, 0);
                self.stream.read_exact(&mut all[32..])?;
                if head[0] == 1 && ours {
                    return Ok(Some(all));
                }
            } else if head[0] == 0 {
                if ours {
                    return Ok(None);
                }
            } else {
                self.events.push_back(head);
            }
        }
    }

    fn atom(&mut self, name: &str) -> Result<u32> {
        let answer = self.ask(16, 0, &[&(name.len() as u16).to_ne_bytes(), &[0, 0], name.as_bytes()])?;
        Ok(answer.map_or(0, |a| u32_at(&a, 8)))
    }

    fn property(&mut self, window: u32, name: u32) -> Result<Vec<u8>> {
        let ints = [window, name, 0, 0, 256].map(u32::to_ne_bytes).concat();
        let Some(a) = self.ask(20, 0, &[&ints])? else { return Ok(vec![]) };
        let len = u32_at(&a, 16) as usize * (a[1] / 8) as usize;
        Ok(a.get(32..32 + len).unwrap_or_default().to_vec())
    }

    fn title(&mut self, window: u32) -> Result<String> {
        const WM_NAME: u32 = 39;
        let mut name = self.property(window, self.atoms.2)?;
        if name.is_empty() {
            name = self.property(window, WM_NAME)?;
        }
        Ok(String::from_utf8_lossy(&name).trim().to_owned())
    }

    /// x, y, width, height.
    fn configure(&mut self, window: u32, to: [u32; 4]) -> Result<()> {
        self.send(12, 0, &[&window.to_ne_bytes(), &0xfu16.to_ne_bytes(), &[0, 0], &to.map(u32::to_ne_bytes).concat()])
    }

    fn raise(&mut self, window: u32) -> Result<()> {
        const STACK: u16 = 0x40;
        self.send(12, 0, &[&window.to_ne_bytes(), &STACK.to_ne_bytes(), &[0, 0], &0u32.to_ne_bytes()])?;
        const TO_ROOT: u8 = 1;
        self.send(42, TO_ROOT, &[&window.to_ne_bytes(), &0u32.to_ne_bytes()])
    }

    fn close(&mut self, window: u32) -> Result<()> {
        let (protocols, delete, _) = self.atoms;
        if self.property(window, protocols)?.as_chunks::<4>().0.iter().any(|a| u32_at(a, 0) == delete) {
            let mut event = vec![33, 32, 0, 0];
            event.extend([window, protocols, delete, 0, 0, 0, 0].map(u32::to_ne_bytes).concat());
            return self.send(25, 0, &[&window.to_ne_bytes(), &0u32.to_ne_bytes(), &event]);
        }
        self.send(113, 0, &[&window.to_ne_bytes()])
    }

    /// What the mouse or the keyboard would send: 2 and 3 a key, 4 and 5 a button, 6 a move.
    fn fake(&mut self, kind: u8, detail: u8, x: i16, y: i16) -> Result<()> {
        let root = self.root.to_ne_bytes();
        self.send(self.xtest, 2, &[&[kind, detail, 0, 0], &[0; 4], &root, &[0; 8], &x.to_ne_bytes(), &y.to_ne_bytes(), &[0; 8]])
    }

    /// The key with this name, and whether it takes Shift. A character the keyboard does not
    /// have is put on a key that has none.
    fn key(&mut self, sym: u32) -> Result<Option<(u8, bool)>> {
        let per = self.per_key;
        for (i, names) in self.keys.chunks_exact(per).enumerate() {
            if let Some(level) = names.iter().take(2).position(|n| *n == sym) {
                return Ok(Some((self.first_key + i as u8, level == 1)));
            }
        }
        let Some(free) = self.keys.chunks_exact(per).position(|names| names.iter().all(|n| *n == 0)) else { return Ok(None) };
        let names = vec![sym; per];
        let code = self.first_key + free as u8;
        self.send(100, 1, &[&[code, per as u8, 0, 0], &names.iter().flat_map(|n| n.to_ne_bytes()).collect::<Vec<u8>>()])?;
        self.keys[free * per..(free + 1) * per].copy_from_slice(&names);
        Ok(Some((code, false)))
    }

    fn act(&mut self, act: Act, windows: &mut Vec<Window>) -> Result<()> {
        match act {
            Act::Move(x, y) => self.fake(6, 0, x, y)?,
            Act::Button(button, down) => {
                // A click brings the window under it to the front, as on a desktop.
                if down
                    && let Some(at) = self.ask(38, 0, &[&self.root.to_ne_bytes()])?
                    && let Some(i) = windows.iter().position(|w| w.id == u32_at(&at, 12))
                {
                    self.front(i, windows)?;
                }
                self.fake(if down { 4 } else { 5 }, button, 0, 0)?;
            }
            Act::Wheel(notches) => {
                for _ in 0..notches.unsigned_abs().min(20) {
                    let button = if notches > 0 { 4 } else { 5 };
                    self.fake(4, button, 0, 0)?;
                    self.fake(5, button, 0, 0)?;
                }
            }
            Act::Key(sym, held) => {
                let shift = self.key(SHIFT)?.map(|k| k.0);
                if let Some((code, needs)) = self.key(sym)? {
                    let shift = shift.filter(|_| needs || held);
                    if let Some(s) = shift {
                        self.fake(2, s, 0, 0)?;
                    }
                    self.fake(2, code, 0, 0)?;
                    self.fake(3, code, 0, 0)?;
                    if let Some(s) = shift {
                        self.fake(3, s, 0, 0)?;
                    }
                }
            }
            Act::Raise(id) => {
                if let Some(i) = windows.iter().position(|w| w.id == id) {
                    self.front(i, windows)?;
                }
            }
            Act::Close(id) => self.close(id)?,
        }
        Ok(())
    }

    fn front(&mut self, i: usize, windows: &mut Vec<Window>) -> Result<()> {
        let window = windows.remove(i);
        self.raise(window.id)?;
        windows.push(window);
        Ok(())
    }

    /// Puts a window in its place, in front of the others.
    fn show(&mut self, window: u32, windows: &mut Vec<Window>) -> Result<()> {
        let Some(size) = self.ask(14, 0, &[&window.to_ne_bytes()])? else { return Ok(()) };
        self.configure(window, placed(u16_at(&size, 16).into(), u16_at(&size, 18).into()))?;
        self.send(8, 0, &[&window.to_ne_bytes()])?;
        // Before it is shown it cannot get the keys: `ask` waits until it is.
        let title = self.title(window)?;
        self.raise(window)?;
        windows.retain(|w| w.id != window);
        windows.push(Window { id: window, title });
        Ok(())
    }

    /// Whether a window is in sight and not a menu or the like, which places itself.
    fn stands(&mut self, window: u32) -> Result<bool> {
        const VIEWABLE: u8 = 2;
        Ok(self.ask(3, 0, &[&window.to_ne_bytes()])?.is_some_and(|a| a[26] == VIEWABLE && a[27] == 0))
    }

    /// Whoever was quicker than Polaris to show a window did so where it liked: these are put in
    /// their places. One that is not shown yet asks from now on.
    fn adopt(&mut self) -> Result<Vec<Window>> {
        let mut windows = vec![];
        for id in self.children()? {
            if self.stands(id)? {
                self.show(id, &mut windows)?;
            }
        }
        Ok(windows)
    }

    fn on_event(&mut self, event: &[u8; 32], windows: &mut Vec<Window>) -> Result<()> {
        let window = u32_at(event, 8);
        match event[0] & 0x7f {
            // UnmapNotify, DestroyNotify
            17 | 18 => windows.retain(|w| w.id != window),
            // MapRequest: a program wants to show a window.
            20 => self.show(window, windows)?,
            // ConfigureRequest: it wants another size (or place, which is not its to choose).
            23 => {
                let Some(now) = self.ask(14, 0, &[&window.to_ne_bytes()])? else { return Ok(()) };
                let asked = u16_at(event, 26);
                let size = |bit: u16, at: usize, was: usize| u32::from(if asked & bit != 0 { u16_at(event, at) } else { u16_at(&now, was) });
                self.configure(window, placed(size(4, 20, 16), size(8, 22, 18)))?;
            }
            _ => {}
        }
        Ok(())
    }

    fn picture(&mut self) -> Result<Vec<u8>> {
        let size = [0, 0, WIDTH as u16, HEIGHT as u16].map(u16::to_ne_bytes).concat();
        const PIXELS: u8 = 2;
        let mut all = self.ask(73, PIXELS, &[&self.root.to_ne_bytes(), &size, &u32::MAX.to_ne_bytes()])?.context("no picture")?;
        ensure!(all.len() >= 32 + (WIDTH * HEIGHT * 4) as usize, "the picture is not 32 bits a pixel");
        all.drain(..32);
        all.truncate((WIDTH * HEIGHT * 4) as usize);
        // Blue, green, red and nothing, in the server's byte order (this computer's).
        for p in all.as_chunks_mut::<4>().0 {
            let v = u32::from_ne_bytes([p[0], p[1], p[2], p[3]]);
            p.copy_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]);
        }
        Ok(all)
    }

    /// Until the screen is closed or nothing was open on it for a while; an error when the
    /// server went away.
    pub fn run(&mut self, acts: &Receiver<Act>, tell: &tokio::sync::watch::Sender<Look>, looked: &Arc<Mutex<Instant>>) -> Result<()> {
        const BACKGROUND: u32 = 1 << 1;
        const EVENT_MASK: u32 = 1 << 11;
        const REDIRECT_AND_NOTIFY: u32 = 1 << 20 | 1 << 19;
        // A gray that tells the edge of a black window as well as of a white one.
        const GRAY: u32 = 0x0050_5050;
        self.send(2, 0, &[&[self.root, BACKGROUND | EVENT_MASK, GRAY, REDIRECT_AND_NOTIFY].map(u32::to_ne_bytes).concat()])?;
        self.send(61, 0, &[&[self.root, 0, 0].map(u32::to_ne_bytes).concat()])?;
        let mut windows = self.adopt()?;
        let mut busy = Instant::now();
        loop {
            let watched = looked.lock().unwrap().elapsed() < WATCHED;
            match acts.recv_timeout(if watched { FRAME } else { REST }) {
                Ok(act) => {
                    self.act(act, &mut windows)?;
                    while let Ok(act) = acts.try_recv() {
                        self.act(act, &mut windows)?;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            // Its answer brings the events along.
            if !self.children()?.is_empty() {
                busy = Instant::now();
            } else if busy.elapsed() > IDLE {
                return Ok(());
            }
            while let Some(event) = self.events.pop_front() {
                self.on_event(&event, &mut windows)?;
            }
            for w in &mut windows {
                w.title = self.title(w.id)?;
            }
            let picture = if watched && !windows.is_empty() { Some(self.picture()?) } else { None };
            tell.send_if_modified(|look| {
                let listed = look.windows != windows;
                if listed {
                    look.windows.clone_from(&windows);
                }
                let gone = windows.is_empty() && look.picture.take().is_some();
                let drawn = picture.is_some() && look.picture.as_deref() != picture.as_ref();
                if drawn {
                    look.picture = picture.map(Arc::new);
                }
                listed || gone || drawn
            });
        }
    }

    fn children(&mut self) -> Result<Vec<u32>> {
        let Some(tree) = self.ask(15, 0, &[&self.root.to_ne_bytes()])? else { bail!("no root window") };
        Ok(tree[32..].as_chunks::<4>().0.iter().take(u16_at(&tree, 16) as usize).map(|c| u32_at(c, 0)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::{Screen, supported, sym_of};

    #[test]
    fn windows_are_centered_and_fit() {
        assert_eq!(placed(280, 200), [500, 300, 280, 200]);
        assert_eq!(placed(4000, 900), [0, 0, WIDTH, HEIGHT]);
    }

    fn wait(look: &tokio::sync::watch::Receiver<Look>, what: &str, ok: impl Fn(&Look) -> bool) {
        for _ in 0..200 {
            if ok(&look.borrow()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{what}: {:?}", look.borrow().windows);
    }

    /// Windows that were there before Polaris was: one in sight, one not shown yet, one that
    /// places itself.
    #[test]
    fn a_window_that_was_quicker_is_put_in_its_place_too() {
        if !supported() {
            return;
        }
        let screen = Screen::open(&std::env::temp_dir().join(format!("polaris-test-quick-{}", std::process::id()))).unwrap();
        let auth = std::fs::read(&screen.seat.auth).unwrap();
        let socket = Path::new("/tmp/.X11-unix").join(format!("X{}", &screen.seat.display[1..]));
        let mut app = Client::connect(&socket, &auth[auth.len() - 16..]).unwrap();
        let mut make = |n: u32, own_place: u32, shown: bool| {
            let window = app.base + n;
            let ints = [window, app.root].map(u32::to_ne_bytes).concat();
            let shape = [0u16, 0, 200, 100, 0, 1].map(u16::to_ne_bytes).concat();
            app.send(1, 0, &[&ints, &shape, &[0u32, 1 << 9, own_place].map(u32::to_ne_bytes).concat()]).unwrap();
            if shown {
                app.send(8, 0, &[&window.to_ne_bytes()]).unwrap();
            }
            window
        };
        let (quick, hidden, menu) = (make(1, 0, true), make(2, 0, false), make(3, 1, true));
        // Another client that comes later finds the one that stands there, and only that.
        let mut late = Client::connect(&socket, &auth[auth.len() - 16..]).unwrap();
        let mut soon = |what: &str, ok: &mut dyn FnMut(&mut Client) -> bool| {
            for _ in 0..100 {
                if ok(&mut late) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("{what}");
        };
        soon("shown", &mut |c| c.stands(quick).unwrap());
        soon("in the middle", &mut |c| {
            let at = c.ask(14, 0, &[&quick.to_ne_bytes()]).unwrap().unwrap();
            (u16_at(&at, 12), u16_at(&at, 14)) == (540, 350)
        });
        soon("on its own", &mut |c| c.children().unwrap().len() == 3 && c.adopt().unwrap().iter().map(|w| w.id).eq([quick]));
        assert!(!late.stands(hidden).unwrap() && !late.stands(menu).unwrap());
    }

    /// The whole way with a real server, where there is one: a program opens a window, it is
    /// seen, clicked and typed into, and closed.
    #[test]
    fn a_window_opens_out_of_sight_and_can_be_used() {
        if !supported() {
            return;
        }
        let screen = Screen::open(&std::env::temp_dir().join(format!("polaris-test-screen-{}", std::process::id()))).unwrap();
        let look = screen.follow();
        let number = &screen.seat.display[1..];
        let socket = Path::new("/tmp/.X11-unix").join(format!("X{number}"));
        assert!(Client::connect(&socket, &[0; 16]).is_err(), "not without the key");
        let auth = std::fs::read(&screen.seat.auth).unwrap();
        let mut app = Client::connect(&socket, &auth[auth.len() - 16..]).unwrap();

        // A red window of 200 by 100 that hears keys and buttons.
        let window = app.base + 1;
        let ints = [window, app.root].map(u32::to_ne_bytes).concat();
        let shape = [0u16, 0, 200, 100, 0, 1].map(u16::to_ne_bytes).concat();
        app.send(1, 0, &[&ints, &shape, &[0u32, 1 << 1 | 1 << 11, 0x00ff_0000, 1 | 1 << 2].map(u32::to_ne_bytes).concat()]).unwrap();
        app.send(18, 0, &[&[window, 39, 31].map(u32::to_ne_bytes).concat(), &[8, 0, 0, 0], &5u32.to_ne_bytes(), b"Hello"]).unwrap();
        app.send(8, 0, &[&window.to_ne_bytes()]).unwrap();
        wait(&look, "listed", |l| l.windows == [Window { id: window, title: "Hello".into() }]);
        let at = |x: usize, y: usize| move |l: &Look| l.picture.as_ref().is_some_and(|p| p[(y * WIDTH as usize + x) * 4..][..4] == [255, 0, 0, 255]);
        wait(&look, "drawn in the middle", at(640, 400));
        assert!(!at(10, 10)(&look.borrow()));

        screen.act(Act::Move(640, 400));
        screen.act(Act::Button(1, true));
        screen.act(Act::Button(1, false));
        screen.act(Act::Key(sym_of('A'), false));
        screen.act(Act::Key(sym_of('€'), false));
        let mut heard = vec![];
        for _ in 0..100 {
            app.children().unwrap();
            heard.extend(app.events.drain(..).filter(|e| matches!(e[0], 2 | 4)).map(|e| (e[0], e[1])));
            if heard.len() >= 4 {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let shift = app.key(SHIFT).unwrap().unwrap().0;
        let a = app.key(sym_of('a')).unwrap().unwrap().0;
        assert_eq!(heard[..3], [(4, 1), (2, shift), (2, a)], "{heard:?}");
        assert_eq!(heard.len(), 4, "a character no key has is typed too: {heard:?}");

        screen.act(Act::Close(window));
        wait(&look, "closed", |l| l.windows.is_empty() && l.picture.is_none());
        let auth = screen.seat.auth.clone();
        drop(screen);
        for _ in 0..100 {
            if !socket.exists() && !auth.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the screen left its files behind");
    }
}
