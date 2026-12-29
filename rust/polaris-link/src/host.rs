//! The computer the agents run on. It takes connections, lets in only the devices it was paired
//! with, tells them what goes on and hands on what they ask for.
//!
//! The app stays in charge: it publishes what devices may see ([`Host::publish`]) and carries
//! out their commands itself ([`HostEvent::Command`]). A command only gets there if the device
//! is allowed it at that moment.

use crate::book::{Book, Device, Key, Phone};
use crate::push::{self, Notice, Service, What};
use crate::relay::{Relay, Relayed};
use crate::ticket::{Place, Ticket};
use crate::wire::{self, Command, Hello, LONGEST, Level, Message, Nonce, Overview, ToDevice, View};
use anyhow::{Context, Result, bail, ensure};
use iroh::Watcher;
use iroh::endpoint::{Connection, Endpoint, Incoming, RecvStream, SendStream};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{Semaphore, mpsc, oneshot, watch};

/// How long a pairing link works.
pub const PAIRING: Duration = Duration::from_secs(600);
/// How many addresses a pairing link names: with more its QR code is too fine to scan. A device
/// hears of all of them once it is in.
const PLACES: usize = 10;
/// How long a device waits for somebody at the host to allow it.
const ALLOWING: Duration = Duration::from_secs(120);
/// How long a connection may take to say who it is.
const HELLO: Duration = Duration::from_secs(10);
/// How many connections may be at that at once.
const STRANGERS: usize = 16;

/// How often a device is told what is new, at most.
const PACE: Duration = Duration::from_millis(100);

/// How long to wait for the usual port. Whoever had it may be about to let go of it: this same
/// host when it was just turned off, or the app that an update has just replaced.
const PORT: Duration = Duration::from_secs(3);

/// What the app has to know or do.
#[derive(Debug)]
pub enum HostEvent {
    /// A device with the right code asks to be let in: see [`Host::decide`].
    PairAsk(PairAsk),
    /// Nobody waits for this one any more.
    PairGone(u64),
    /// Devices came, went or changed.
    Devices,
    /// A device turned to another thread: tell of each in [`Host::watched`] what there is
    /// ([`Host::show_thread`]).
    Look,
    /// Never [`Command::Watch`], [`Command::Earlier`] or [`Command::Notify`], which the host sees
    /// to.
    Command { device: Device, command: Command, reply: Reply },
    /// A device goes back in a thread.
    Earlier { thread: String, before: usize, reply: Earlier },
    /// Something could not be kept on disk: for the user here, not for the device.
    Trouble(String),
    /// How this computer stands with its relay is no longer the same ([`Host::relayed`]).
    Relay,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PairAsk {
    pub key: u64,
    /// The device's name for itself: anybody can say anything here.
    pub name: String,
    /// Six digits, which the right device shows too. The user has to compare them.
    pub number: String,
}

/// Where the outcome of a command goes. Dropped: the device hears that it was not done.
#[derive(Debug)]
pub struct Reply(oneshot::Sender<Result<Option<String>, String>>);

impl Reply {
    /// `Ok`: done, with the id of the thread that was made for it, if one was.
    pub fn send(self, outcome: Result<Option<String>, String>) {
        let _ = self.0.send(outcome);
    }
}

/// Where a thread's messages just before a place go.
#[derive(Debug)]
pub struct Earlier(oneshot::Sender<Vec<Message>>);

impl Earlier {
    /// The last of `messages` is the one just before the place that was asked for. A hundred or
    /// so do: only so many go out at once. Not to be called, but dropped, if the thread is not
    /// that long any more.
    pub fn send(self, messages: Vec<Message>) {
        let _ = self.0.send(messages);
    }
}

/// What devices may see.
#[derive(Default)]
struct Shown {
    overview: Option<Arc<Overview>>,
    /// The threads somebody watches. `None`: there is no such thread.
    threads: HashMap<String, Option<Arc<View>>>,
}

/// What a device was told so far.
#[derive(Default)]
struct Told {
    overview: Option<Arc<Overview>>,
    /// The thread it watches, and the place of the first message it has of that.
    watches: Option<String>,
    view: Option<Arc<View>>,
    has: usize,
    gone: bool,
}

/// A command as it comes, which may be one this version does not know.
#[derive(serde::Deserialize)]
struct Asked {
    id: u64,
    #[serde(flatten)]
    command: serde_json::Map<String, serde_json::Value>,
}

struct Pairing {
    code: String,
    until: Instant,
}

/// A device that is connected now.
struct Line {
    device: String,
    connection: Connection,
    watches: Option<String>,
}

struct Inner {
    name: String,
    book: Mutex<Book>,
    pairing: Mutex<Option<Pairing>>,
    /// Devices that wait to be allowed.
    waiting: Mutex<HashMap<u64, oneshot::Sender<Option<Level>>>>,
    lines: Mutex<HashMap<u64, Line>>,
    shown: watch::Sender<Shown>,
    /// Counts changes to what devices may do.
    levels: watch::Sender<u64>,
    /// Where this computer is, and its relay.
    at: watch::Sender<(Vec<SocketAddr>, Option<Relay>)>,
    events: mpsc::UnboundedSender<HostEvent>,
    strangers: Arc<Semaphore>,
    next: AtomicU64,
}

pub struct Host {
    endpoint: Endpoint,
    inner: Arc<Inner>,
    tasks: [tokio::task::JoinHandle<()>; 3],
    runtime: tokio::runtime::Handle,
    taken: Option<u16>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Host")
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A lock that a panic elsewhere does not take away.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A name as it can be shown: one short line.
fn tidy(name: &str) -> String {
    // Direction marks could make a name read as something else.
    let odd = |c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
    let name: String = name.chars().filter(|c| !odd(*c)).take(40).collect();
    match name.trim() {
        "" => "Unnamed device".into(),
        n => n.to_owned(),
    }
}

/// The addresses that go into a pairing link: those of home networks first.
fn nearest(mut place: Place) -> Place {
    place.at.sort_by_key(|a| (a.is_ipv6(), *a));
    // A relay takes the room of two, and does for all that are left out.
    place.at.truncate(if place.relay.is_some() { PLACES - 2 } else { PLACES });
    place
}

/// Compares two codes in the same time wherever they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

impl Host {
    /// Starts to listen. `dir`: where the key, the devices and the relay are kept; `name`: what
    /// devices call this computer. The relay need not answer ([`Host::relayed`]). Must be called in
    /// a tokio runtime.
    pub async fn start(dir: &Path, name: &str) -> Result<(Host, mpsc::UnboundedReceiver<HostEvent>)> {
        let book = Book::open(dir)?;
        // A newer Polaris may have kept one that this version cannot use.
        let relay = book.relay().filter(|r| r.config().is_ok()).cloned();
        let key = Key::in_folder(dir)?.0;
        let until = Instant::now() + PORT;
        let (endpoint, taken) = loop {
            match crate::endpoint(key.clone(), book.port(), true, relay.as_ref()).await {
                Ok(e) => break (e, None),
                Err(_) if Instant::now() < until => tokio::time::sleep(Duration::from_millis(100)).await,
                // Another program has it: then it is any other one, until the next start.
                Err(_) => break (crate::endpoint(key, 0, true, relay.as_ref()).await?, Some(book.port())),
            }
        };
        let mut address = endpoint.watch_addr();
        let (events, heard) = mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
            name: tidy(name),
            book: Mutex::new(book),
            pairing: Mutex::default(),
            waiting: Mutex::default(),
            lines: Mutex::default(),
            shown: watch::channel(Shown::default()).0,
            levels: watch::channel(0).0,
            at: watch::channel((address.get().ip_addrs().copied().collect(), relay)).0,
            events,
            strangers: Arc::new(Semaphore::new(STRANGERS)),
            next: AtomicU64::new(1),
        });
        let accepting = tokio::spawn({
            let (endpoint, inner) = (endpoint.clone(), inner.clone());
            async move {
                while let Some(incoming) = endpoint.accept().await {
                    let Ok(pass) = inner.strangers.clone().try_acquire_owned() else {
                        incoming.refuse();
                        continue;
                    };
                    let inner = inner.clone();
                    tokio::spawn(async move {
                        // What goes wrong with one connection is that device's to notice.
                        let _ = inner.serve(incoming, pass).await;
                    });
                }
            }
        });
        let moving = tokio::spawn({
            let inner = inner.clone();
            async move {
                while let Ok(now) = address.updated().await {
                    let now: Vec<_> = now.ip_addrs().copied().collect();
                    inner.at.send_if_modified(|(at, _)| {
                        let moved = *at != now;
                        *at = now;
                        moved
                    });
                }
            }
        });
        let relaying = tokio::spawn({
            let (mut status, inner) = (endpoint.home_relay_status(), inner.clone());
            async move {
                let mut before = crate::standing(&status.get());
                while let Ok(now) = status.updated().await {
                    let now = crate::standing(&now);
                    if std::mem::replace(&mut before, now) != now {
                        let _ = inner.events.send(HostEvent::Relay);
                    }
                }
            }
        });
        let runtime = tokio::runtime::Handle::current();
        Ok((Host { endpoint, inner, tasks: [accepting, moving, relaying], runtime, taken }, heard))
    }

    /// Ends all connections and listens no more. The port is free once the host is dropped.
    pub fn stop(&self) {
        self.tasks.iter().for_each(|t| t.abort());
        for line in lock(&self.inner.lines).values() {
            line.connection.close(0u32.into(), b"stopped");
        }
        let endpoint = self.endpoint.clone();
        self.runtime.spawn(async move { endpoint.close().await });
    }

    /// The usual port, if another program has it. Paired devices do not find this computer then:
    /// the user has to be told.
    pub fn port_taken(&self) -> Option<u16> {
        self.taken
    }

    /// Where devices find this computer.
    pub fn place(&self) -> Place {
        let addr = self.endpoint.addr();
        Place { id: addr.id.to_string(), at: addr.ip_addrs().copied().collect(), relay: self.inner.at.borrow().1.clone() }
    }

    /// Takes another relay, or none. This computer changes over with its next start, and devices
    /// that are connected hear of it at once, so that they find it again: give the news a second
    /// to get out before.
    pub fn set_relay(&self, relay: Option<Relay>) -> Result<()> {
        lock(&self.inner.book).set_relay(relay.clone())?;
        self.inner.at.send_if_modified(|(_, old)| {
            let changed = *old != relay;
            *old = relay;
            changed
        });
        Ok(())
    }

    /// How this computer stands with the relay it was started with. Without one it is
    /// [`Relayed::Away`].
    pub fn relayed(&self) -> Relayed {
        crate::relayed(&self.endpoint)
    }

    /// The service that has notifications shown on phones.
    pub fn push(&self) -> Option<Service> {
        lock(&self.inner.book).push().cloned()
    }

    pub fn set_push(&self, service: Option<Service>) -> Result<()> {
        lock(&self.inner.book).set_push(service)
    }

    /// Has a notification shown on the devices that want them and are not connected now, once
    /// (`all`: on all that want them). What came of it for each, by its name; none without a push
    /// service. An error: the service was not reached, or does not take it.
    pub fn notify(&self, what: What, all: bool) -> impl Future<Output = Result<Vec<(String, push::Reply)>>> + Send + use<> {
        let online = if all { HashSet::new() } else { self.online() };
        let to: Vec<_> = self.devices().into_iter().filter(|d| !online.contains(&d.id)).filter_map(|d| Some((d.id, d.name, d.phone?))).collect();
        let (service, endpoint, inner) = (self.push(), self.endpoint.clone(), self.inner.clone());
        async move {
            let Some(service) = service else { return Ok(vec![]) };
            let mut told = vec![];
            for (id, name, phone) in to {
                let notice = Notice { token: phone.token.clone(), sandbox: phone.sandbox, what };
                let reply = push::send(&endpoint, &service, &notice).await?;
                if reply == push::Reply::Gone {
                    // Not if the device came with a new one meanwhile.
                    inner.set_phone(&id, |now| if now.as_ref() == Some(&phone) { *now = None });
                }
                told.push((name, reply));
            }
            Ok(told)
        }
    }

    /// Makes a pairing link. It works once, for [`PAIRING`], and takes the place of the last one.
    pub fn pair(&self) -> Ticket {
        let code: String = crate::nonce()[..16].iter().map(|b| format!("{b:02x}")).collect();
        *lock(&self.inner.pairing) = Some(Pairing { code: code.clone(), until: Instant::now() + PAIRING });
        Ticket { place: nearest(self.place()), code }
    }

    /// The last pairing link works no more.
    pub fn end_pairing(&self) {
        *lock(&self.inner.pairing) = None;
    }

    /// Whether a pairing link can still be used.
    pub fn pairing(&self) -> bool {
        lock(&self.inner.pairing).as_ref().is_some_and(|p| p.until > Instant::now())
    }

    /// Lets a device in that asked ([`HostEvent::PairAsk`]), or not (`None`).
    pub fn decide(&self, key: u64, level: Option<Level>) {
        if let Some(tx) = lock(&self.inner.waiting).remove(&key) {
            let _ = tx.send(level);
        }
    }

    pub fn devices(&self) -> Vec<Device> {
        lock(&self.inner.book).devices().to_vec()
    }

    /// The ids of the devices that are connected now.
    pub fn online(&self) -> HashSet<String> {
        lock(&self.inner.lines).values().map(|l| l.device.clone()).collect()
    }

    /// Changes what a device may do, at once.
    pub fn set_level(&self, id: &str, level: Level) -> Result<()> {
        lock(&self.inner.book).edit(id, |d| d.level = level)?;
        self.inner.levels.send_modify(|n| *n += 1);
        Ok(())
    }

    /// Forgets a device and ends its connections.
    pub fn remove(&self, id: &str) -> Result<()> {
        let gone = lock(&self.inner.book).remove(id);
        for line in lock(&self.inner.lines).values().filter(|l| l.device == id) {
            line.connection.close(1u32.into(), b"removed");
        }
        gone
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        lock(&self.inner.book).set_enabled(on)
    }

    /// The threads somebody watches.
    pub fn watched(&self) -> HashSet<String> {
        self.inner.watched()
    }

    /// Sets what devices see of all projects and threads. Each is sent what is new to it.
    pub fn show(&self, overview: Overview) {
        let new = overview.fit();
        self.inner.shown.send_if_modified(|s| {
            let changed = s.overview.as_deref() != Some(&new);
            if changed {
                s.overview = Some(Arc::new(new));
            }
            changed
        });
    }

    /// Sets what devices see of one thread that somebody watches: its latest messages, a few
    /// hundred or fewer. `None`: there is no such thread.
    pub fn show_thread(&self, id: &str, view: Option<View>) {
        let watched = self.watched();
        let new = view.map(View::fit);
        self.inner.shown.send_if_modified(|s| {
            s.threads.retain(|id, _| watched.contains(id));
            let changed = watched.contains(id) && s.threads.get(id).map(Option::as_deref) != Some(new.as_ref());
            if changed {
                s.threads.insert(id.to_owned(), new.map(Arc::new));
            }
            changed
        });
    }
}

/// Takes a connection off the list of those that are open, however it ends.
struct Listed<'a>(&'a Inner, u64);

impl Drop for Listed<'_> {
    fn drop(&mut self) {
        lock(&self.0.lines).remove(&self.1);
        let _ = self.0.events.send(HostEvent::Devices);
    }
}

/// The same for a device that waits to be allowed.
struct Pending<'a>(&'a Inner, u64);

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        lock(&self.0.waiting).remove(&self.1);
        let _ = self.0.events.send(HostEvent::PairGone(self.1));
    }
}

impl Inner {
    async fn serve(&self, incoming: Incoming, pass: tokio::sync::OwnedSemaphorePermit) -> Result<()> {
        let hello = async {
            let connection = incoming.await?;
            let (tx, mut rx) = connection.accept_bi().await?;
            let hello: Hello = wire::read(&mut rx, 4096).await?;
            anyhow::Ok((connection, tx, rx, hello))
        };
        let (connection, mut tx, mut rx, hello) = tokio::time::timeout(HELLO, hello).await.context("no greeting")??;
        // The key the connection was made with: nobody else can have it.
        let id = connection.remote_id().to_string();

        if let Err(why) = self.admit(&connection, &mut tx, &mut rx, &id, hello).await {
            wire::write(&mut tx, &ToDevice::Refused { why: format!("{why:#}") }).await?;
            tx.finish()?;
            // The device closes once it has read that.
            let _ = tokio::time::timeout(Duration::from_secs(3), connection.closed()).await;
            connection.close(1u32.into(), b"refused");
            return Err(why);
        }
        drop(pass);

        let line = self.next.fetch_add(1, Ordering::Relaxed);
        lock(&self.lines).insert(line, Line { device: id.clone(), connection: connection.clone(), watches: None });
        let _listed = Listed(self, line);
        // It may have been removed between the look into the book and its place on the list.
        let level = self.level(&id).context("removed").inspect_err(|_| connection.close(1u32.into(), b"removed"))?;
        let noted = lock(&self.book).edit(&id, |d| d.last_seen = now());
        self.trouble(noted);
        let _ = self.events.send(HostEvent::Devices);
        let mut at = self.at.subscribe();
        let (here, relay) = at.borrow_and_update().clone();
        wire::write(&mut tx, &ToDevice::Welcome { host: self.name.clone(), level, at: here, relay }).await?;

        // Reading a message cannot be broken off half-way, so it has a task of its own.
        let (asked, mut requests) = mpsc::channel(16);
        let reader = tokio::spawn(async move {
            while let Ok(request) = wire::read::<Asked>(&mut rx, LONGEST).await {
                if asked.send(request).await.is_err() {
                    break;
                }
            }
        });
        let ended = tokio::select! {
            e = self.talk(&mut tx, &id, line, level, &mut requests, at) => e,
            _ = connection.closed() => Ok(()),
        };
        reader.abort();
        connection.close(0u32.into(), b"bye");
        ended
    }

    /// Whether the device may come in: it is paired, or it has the code and is allowed now.
    async fn admit(&self, connection: &Connection, tx: &mut SendStream, rx: &mut RecvStream, id: &str, hello: Hello) -> Result<()> {
        let Some(code) = hello.code else {
            ensure!(self.level(id).is_some(), "This device is not paired with this computer.");
            return Ok(());
        };
        {
            let mut pairing = lock(&self.pairing);
            match pairing.as_ref() {
                Some(p) if p.until > Instant::now() && same(&p.code, &code) => *pairing = None,
                _ => bail!("This pairing link was used already or is too old. Make a new one."),
            }
        }
        // The order matters: see `crate::number`.
        let own = crate::nonce();
        wire::write(tx, &ToDevice::Sealed { seal: crate::seal(connection, &own)? }).await?;
        let theirs: Nonce = tokio::time::timeout(HELLO, wire::read(rx, 4096)).await.ok().context("The device did not answer.")??;
        let number = crate::number(connection, &own, &theirs.nonce)?;

        let name = tidy(&hello.name);
        let key = self.next.fetch_add(1, Ordering::Relaxed);
        let (decide, decided) = oneshot::channel();
        lock(&self.waiting).insert(key, decide);
        let _pending = Pending(self, key);
        let _ = self.events.send(HostEvent::PairAsk(PairAsk { key, name: name.clone(), number }));
        wire::write(tx, &ToDevice::Waiting { nonce: own }).await?;
        let level = tokio::select! {
            d = tokio::time::timeout(ALLOWING, decided) => d.ok().context("Nobody at the computer answered.")?.ok().flatten(),
            _ = connection.closed() => bail!("the device left"),
        };
        let Some(level) = level else { bail!("The computer declined this device.") };
        let at = now();
        let added = lock(&self.book).add(Device { id: id.to_owned(), name, level, paired_at: at, last_seen: at, phone: None });
        ensure!(self.trouble(added), "The computer could not save this device. It says why.");
        Ok(())
    }

    /// Tells the user here what went wrong, which may name folders. Whether nothing did.
    fn trouble(&self, r: Result<()>) -> bool {
        if let Err(e) = &r {
            let _ = self.events.send(HostEvent::Trouble(format!("{e:#}")));
        }
        r.is_ok()
    }

    /// Changes where notifications reach a device. `false`: that could not be kept.
    fn set_phone(&self, id: &str, change: impl FnOnce(&mut Option<Phone>)) -> bool {
        let mut changed = false;
        let kept = lock(&self.book).edit(id, |d| {
            let before = d.phone.clone();
            change(&mut d.phone);
            changed = d.phone != before;
        });
        if changed {
            let _ = self.events.send(HostEvent::Devices);
        }
        self.trouble(kept)
    }

    /// A device wants notifications, or no more of them.
    fn reach(&self, id: &str, token: Option<String>, sandbox: bool) -> Result<Option<String>, String> {
        let token = token.map(push::Token::try_from).transpose().map_err(|e| e.to_string())?;
        let wanted = token.is_some();
        if !self.set_phone(id, |phone| *phone = token.map(|token| Phone { token, sandbox })) {
            return Err("The computer could not save that. It says why.".into());
        }
        if wanted && lock(&self.book).push().is_none() {
            return Err("This computer has no push service yet. It is set up there, under Settings \u{2192} Connections.".into());
        }
        Ok(None)
    }

    fn watched(&self) -> HashSet<String> {
        lock(&self.lines).values().filter_map(|l| l.watches.clone()).collect()
    }

    fn level(&self, id: &str) -> Option<Level> {
        lock(&self.book).device(id).map(|d| d.level)
    }

    /// Tells a device what is new, and does what it asks, until one of the two goes.
    async fn talk(&self, tx: &mut SendStream, id: &str, line: u64, mut level: Level, requests: &mut mpsc::Receiver<Asked>, mut at: watch::Receiver<(Vec<SocketAddr>, Option<Relay>)>) -> Result<()> {
        let mut shown = self.shown.subscribe();
        let mut levels = self.levels.subscribe();
        // It may have changed since it was looked up for the greeting.
        levels.mark_changed();
        let mut told = Told::default();
        // What changes in between goes out together.
        let (mut new, mut due) = (true, tokio::time::Instant::now());
        loop {
            tokio::select! {
                request = requests.recv() => {
                    let Some(Asked { id: n, command }) = request else { return Ok(()) };
                    let outcome = match serde_json::from_value(command.into()) {
                        Err(_) => Err("The computer does not know that. Its Polaris may need an update.".into()),
                        Ok(Command::Watch { thread }) => {
                            told = Told { overview: told.overview, watches: thread.clone(), ..Told::default() };
                            if let Some(l) = lock(&self.lines).get_mut(&line) {
                                l.watches = thread;
                            }
                            let _ = self.events.send(HostEvent::Look);
                            (new, due) = (true, tokio::time::Instant::now());
                            Ok(None)
                        }
                        Ok(Command::Earlier) => match self.earlier(&mut told).await {
                            Ok(messages) => {
                                wire::write(tx, &messages).await?;
                                Ok(None)
                            }
                            Err(why) => Err(why),
                        },
                        Ok(Command::Notify { token, sandbox }) => self.reach(id, token, sandbox),
                        Ok(command) => self.run(id, command).await,
                    };
                    let (error, thread) = match outcome {
                        Ok(thread) => (None, thread),
                        Err(e) => (Some(e), None),
                    };
                    wire::write(tx, &ToDevice::Reply { id: n, error, thread }).await?;
                }
                _ = levels.changed() => {
                    let now = self.level(id).context("removed")?;
                    if now != level {
                        level = now;
                        wire::write(tx, &ToDevice::Level { level }).await?;
                    }
                }
                moved = at.changed() => {
                    moved?;
                    let (at, relay) = at.borrow_and_update().clone();
                    wire::write(tx, &ToDevice::Place { at, relay }).await?;
                }
                changed = shown.changed() => {
                    changed?;
                    new = true;
                }
                () = tokio::time::sleep_until(due), if new => {
                    new = false;
                    self.tell(tx, &mut told).await?;
                    due = tokio::time::Instant::now() + PACE;
                }
            }
        }
    }

    /// Tells a device what is new to it.
    async fn tell(&self, tx: &mut SendStream, told: &mut Told) -> Result<()> {
        let (overview, thread) = {
            let shown = self.shown.borrow();
            (shown.overview.clone(), told.watches.as_ref().and_then(|t| shown.threads.get(t).cloned()))
        };
        if let Some(now) = overview {
            if let Some(news) = now.since(told.overview.as_deref()) {
                wire::write(tx, &ToDevice::Overview(news)).await?;
            }
            told.overview = Some(now);
        }
        match (thread, &told.watches) {
            (Some(Some(now)), _) => {
                let update = match &told.view {
                    Some(old) => now.since(old, told.has),
                    None => Some(now.whole()),
                };
                if let Some(update) = update {
                    if update.fresh {
                        told.has = update.from;
                    }
                    wire::write(tx, &ToDevice::Thread(update.into())).await?;
                }
                (told.view, told.gone) = (Some(now), false);
            }
            (Some(None), Some(thread)) if !told.gone => {
                wire::write(tx, &ToDevice::Gone { thread: thread.clone() }).await?;
                (told.view, told.gone) = (None, true);
            }
            // The app has not looked yet, or it was told.
            _ => {}
        }
        Ok(())
    }

    /// What came before the messages a device has.
    async fn earlier(&self, told: &mut Told) -> Result<ToDevice, String> {
        let (Some(thread), Some(_)) = (told.watches.clone(), &told.view) else { return Err("No thread is open.".into()) };
        let mut messages = vec![];
        if told.has > 0 {
            let (tx, rx) = oneshot::channel();
            let _ = self.events.send(HostEvent::Earlier { thread: thread.clone(), before: told.has, reply: Earlier(tx) });
            messages = rx.await.map_err(|_| "The thread changed. Open it again.")?;
            // More than there are places is not of this thread.
            messages.drain(..messages.len().saturating_sub(told.has));
            messages.iter_mut().for_each(Message::fit);
            messages.drain(..messages.len() - wire::page(&messages));
        }
        told.has -= messages.len();
        Ok(ToDevice::Earlier { thread, start: told.has, messages })
    }

    /// Hands a command to the app, if the device is allowed it now.
    async fn run(&self, id: &str, command: Command) -> Result<Option<String>, String> {
        let device = lock(&self.book).device(id).cloned().ok_or("This device is not paired with this computer.")?;
        if device.level < command.needs() {
            return Err(format!("This device may not do that: its access is \u{201c}{}\u{201d}.", device.level));
        }
        let (tx, rx) = oneshot::channel();
        self.events.send(HostEvent::Command { device, command, reply: Reply(tx) }).map_err(|_| "Polaris is closing.")?;
        rx.await.map_err(|_| "Polaris did not do it.".to_owned())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_one_short_line() {
        assert_eq!(tidy("  Star's iPhone\n"), "Star's iPhone");
        assert_eq!(tidy("\u{202e}evil\u{0}"), "evil");
        assert_eq!(tidy(" \n"), "Unnamed device");
        assert_eq!(tidy(&"x".repeat(500)).len(), 40);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_pairing_link_works_for_ten_minutes() {
        let dir = std::env::temp_dir().join(format!("polaris-link-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (host, _events) = Host::start(&dir, "Mac mini").await.unwrap();
        let ticket = host.pair();
        assert!(host.pairing());
        let left = lock(&host.inner.pairing).as_ref().unwrap().until - Instant::now();
        assert!(left <= PAIRING && left > PAIRING - Duration::from_secs(5));
        // Ten minutes later.
        lock(&host.inner.pairing).as_mut().unwrap().until = Instant::now();
        assert!(!host.pairing());
        let late = crate::client::Client::pair(&Key::generate(), "Phone", &ticket, |_| panic!("it was asked about")).await;
        assert!(late.err().expect("it came in").to_string().contains("too old"));
        assert!(host.devices().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_level_set_while_a_device_comes_in_reaches_it() {
        let dir = std::env::temp_dir().join(format!("polaris-link-level-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("devices.json"), r#"{"port":0}"#).unwrap();
        let (host, mut events) = Host::start(&dir, "Mac mini").await.unwrap();
        let (key, place) = (Key::generate(), host.place());
        let id = key.0.public().to_string();
        lock(&host.inner.book).add(Device { id: id.clone(), name: "Phone".into(), level: Level::Full, paired_at: 1, last_seen: 1, phone: None }).unwrap();
        let device = tokio::spawn(async move { crate::client::Client::connect(&key, "Phone", &place).await });
        // Its greeting has to wait for this, and by then its level was looked up.
        let until = Instant::now() + Duration::from_secs(20);
        host.inner.at.send_if_modified(|_| {
            while !matches!(events.try_recv(), Ok(HostEvent::Devices)) {
                assert!(Instant::now() < until, "it did not come in");
                std::thread::sleep(Duration::from_millis(1));
            }
            host.set_level(&id, Level::View).unwrap();
            false
        });
        let (client, mut news) = device.await.unwrap().unwrap();
        assert_eq!(client.level, Level::Full, "it was greeted with the one it had");
        let heard = async {
            loop {
                if let ToDevice::Level { level } = news.recv().await.expect("it was cut off") {
                    break level;
                }
            }
        };
        assert_eq!(tokio::time::timeout(Duration::from_secs(5), heard).await.expect("it heard nothing"), Level::View);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pairing_link_names_a_few_addresses() {
        let at = |s: &str| s.parse::<SocketAddr>().unwrap();
        let many = (1..=20).map(|i| at(&format!("[2001:db8::{i}]:47811"))).chain([at("192.168.1.5:47811"), at("10.0.0.2:47811")]).collect();
        let mut place = nearest(Place { id: "k".into(), at: many, relay: None });
        assert_eq!((place.id.as_str(), place.at.len()), ("k", PLACES));
        assert_eq!(place.at[..3], [at("10.0.0.2:47811"), at("192.168.1.5:47811"), at("[2001:db8::1]:47811")]);
        place.relay = Some(Relay::new("https://relay.example.com", "t").unwrap());
        assert_eq!(nearest(place).at.len(), PLACES - 2);
    }

    #[test]
    fn codes_are_compared_whole() {
        assert!(same("abcd", "abcd"));
        assert!(!same("abcd", "abce") && !same("abcd", "abc") && !same("", "a"));
    }
}
