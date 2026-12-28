//! A device's line to one computer, for an app that shows what goes on there: it is kept up,
//! what the computer tells is put together, and each request gets its outcome.
//!
//! Only looking is done again by itself after the line was lost: the thread on show is asked for
//! anew. What changes something is never sent twice.

use crate::book::Key;
use crate::client::{Client, Refused};
use crate::ticket::Place;
use crate::wire::{Command, Level, Message, Overview, ThreadInfo, ToDevice, Update, View, Waits};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

/// How long to wait before the computer is tried again: longer each time, up to the last.
const AGAIN: [Duration; 5] = [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(4), Duration::from_secs(8), Duration::from_secs(15)];

/// A connection that lasted less than this counts as a try that failed: something ends it.
const SHORT: Duration = Duration::from_secs(10);

const NOT_THERE: &str = "This device is not connected to the computer.";
const LOST: &str = "The connection was lost before the computer answered. See whether it was done before you try again.";

/// How the line stands.
#[cfg_attr(feature = "phone", derive(uniffi::Enum))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// The app does not look at it ([`Line::rest`]).
    Resting,
    Connecting,
    /// `level`: what this device may do there.
    Connected { host: String, level: Level },
    /// The computer does not answer. It is tried again by itself.
    Away { why: String },
    /// The computer does not let this device in: it was removed there, for example. It is not
    /// tried again before [`Line::wake`].
    Out { why: String },
}

/// What is new in the thread on show.
#[cfg_attr(feature = "phone", derive(uniffi::Record))]
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub info: ThreadInfo,
    pub waits: Waits,
    /// The place in the thread of the first message there is here.
    pub start: u32,
    /// From this place on the messages are these now, and there are no others after them.
    pub from: u32,
    pub messages: Vec<Message>,
}

/// What the app hears.
#[cfg_attr(feature = "phone", derive(uniffi::Enum))]
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Standing(Standing),
    /// Where the computer can be found: to be kept for the next time.
    Place(Place),
    Overview(Overview),
    Thread(Change),
    /// Messages from before those there are. `start`: the place of the first.
    Earlier { thread: String, start: u32, messages: Vec<Message> },
    /// The thread on show is gone.
    Gone { thread: String },
}

/// The id of a thread that was made, or why it was not done.
pub type Outcome = Result<Option<String>, String>;

enum Do {
    Ask(Command, oneshot::Sender<Outcome>),
    Watch(Option<String>),
    Rest,
    Wake,
}

/// The app's end of the line. Dropped: the line is given up.
pub struct Line(mpsc::UnboundedSender<Do>);

impl Line {
    /// Connects to a computer this device was paired with, and stays connected. Must be called in
    /// a tokio runtime.
    pub fn open(key: Key, name: String, place: Place) -> (Line, mpsc::UnboundedReceiver<News>) {
        let (tell, heard) = mpsc::unbounded_channel();
        let (tx, orders) = mpsc::unbounded_channel();
        let keeper = Keeper { key, name, place, tell, orders, thread: None, overview: Overview::default(), view: None, awake: true };
        tokio::spawn(keeper.run());
        (Line(tx), heard)
    }

    /// Has something done, once. Without a connection it is not done, now or later.
    /// ([`Command::Watch`] is not for this: see [`Line::watch`].)
    pub async fn ask(&self, command: Command) -> Outcome {
        let (tx, rx) = oneshot::channel();
        self.0.send(Do::Ask(command, tx)).map_err(|_| NOT_THERE)?;
        rx.await.map_err(|_| LOST)?
    }

    /// The thread on show, also after the line was lost and found again.
    pub fn watch(&self, thread: Option<String>) {
        let _ = self.0.send(Do::Watch(thread));
    }

    /// The app goes to the background: the line is let go of.
    pub fn rest(&self) {
        let _ = self.0.send(Do::Rest);
    }

    /// The app is looked at again, or the user wants it tried now.
    pub fn wake(&self) {
        let _ = self.0.send(Do::Wake);
    }
}

struct Keeper {
    key: Key,
    name: String,
    place: Place,
    tell: mpsc::UnboundedSender<News>,
    orders: mpsc::UnboundedReceiver<Do>,
    /// The thread on show.
    thread: Option<String>,
    overview: Overview,
    view: Option<View>,
    awake: bool,
}

/// Why a stay with the computer ended.
enum End {
    /// The app has no use for the line any more.
    Dropped,
    Resting,
    Lost,
}

/// When to try again, after so many tries.
fn later(tries: &mut usize) -> Option<Instant> {
    let wait = AGAIN[(*tries).min(AGAIN.len() - 1)];
    *tries += 1;
    Some(Instant::now() + wait)
}

impl Keeper {
    async fn run(mut self) {
        let mut tries = 0;
        loop {
            while !self.awake {
                self.stands(Standing::Resting);
                let Some(order) = self.orders.recv().await else { return };
                self.idle(order);
            }
            self.stands(Standing::Connecting);
            let (key, name, place) = (self.key.clone(), self.name.clone(), self.place.clone());
            let mut connecting = std::pin::pin!(Client::connect(&key, &name, &place));
            let met = loop {
                tokio::select! {
                    met = &mut connecting => break Some(met),
                    order = self.orders.recv() => {
                        let Some(order) = order else { return };
                        self.idle(order);
                        if !self.awake {
                            break None;
                        }
                    }
                }
            };
            let again = match met {
                None => continue,
                Some(Ok((client, news))) => {
                    let since = Instant::now();
                    match self.stay(client, news).await {
                        End::Dropped => return,
                        End::Lost if since.elapsed() < SHORT => {
                            self.stands(Standing::Connecting);
                            later(&mut tries)
                        }
                        End::Lost | End::Resting => {
                            tries = 0;
                            continue;
                        }
                    }
                }
                Some(Err(e)) if e.is::<Refused>() => {
                    self.stands(Standing::Out { why: e.to_string() });
                    None
                }
                Some(Err(e)) => {
                    self.stands(Standing::Away { why: e.to_string() });
                    later(&mut tries)
                }
            };
            // Until it is time, or the user does not want to wait.
            loop {
                let time = async {
                    match again {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    () = time => break,
                    order = self.orders.recv() => {
                        let Some(order) = order else { return };
                        if self.idle(order) {
                            tries = 0;
                            break;
                        }
                    }
                }
            }
        }
    }

    fn say(&self, news: News) {
        let _ = self.tell.send(news);
    }

    fn stands(&self, standing: Standing) {
        self.say(News::Standing(standing));
    }

    /// Takes an order while there is no connection. Whether it changes what to do now.
    fn idle(&mut self, order: Do) -> bool {
        match order {
            Do::Ask(_, reply) => {
                let _ = reply.send(Err(NOT_THERE.into()));
                return false;
            }
            Do::Watch(thread) => {
                self.turn_to(thread);
                return false;
            }
            Do::Rest => self.awake = false,
            Do::Wake => self.awake = true,
        }
        true
    }

    fn turn_to(&mut self, thread: Option<String>) {
        if self.thread != thread {
            (self.thread, self.view) = (thread, None);
        }
    }

    /// Is connected, until that ends.
    async fn stay(&mut self, mut client: Client, mut news: mpsc::Receiver<ToDevice>) -> End {
        self.place = client.place.clone();
        self.say(News::Place(self.place.clone()));
        self.stands(Standing::Connected { host: client.host.clone(), level: client.level });
        // What was asked and has no answer yet. It goes with this: the one who asked hears then
        // that the line was lost.
        let mut asked: HashMap<u64, oneshot::Sender<Outcome>> = HashMap::new();
        if self.thread.is_some() && !self.look(&mut client).await {
            return End::Lost;
        }
        loop {
            tokio::select! {
                message = news.recv() => match message {
                    None => return End::Lost,
                    Some(ToDevice::Overview(o)) => {
                        self.overview.apply(o);
                        self.say(News::Overview(self.overview.clone()));
                    }
                    Some(ToDevice::Thread(update)) => {
                        if self.take(*update).is_err() {
                            // The two do not fit: it is asked for from the start.
                            self.view = None;
                            if !self.look(&mut client).await {
                                return End::Lost;
                            }
                        }
                    }
                    Some(ToDevice::Earlier { thread, start, messages }) => {
                        if let Some(view) = self.view.as_mut().filter(|v| v.info.id == thread)
                            && view.apply_earlier(&thread, start, messages.clone()).is_ok()
                        {
                            self.say(News::Earlier { thread, start: start as u32, messages });
                        }
                    }
                    Some(ToDevice::Gone { thread }) => {
                        if self.thread.as_deref() == Some(&thread) {
                            self.view = None;
                            self.say(News::Gone { thread });
                        }
                    }
                    Some(ToDevice::Level { level }) => self.stands(Standing::Connected { host: client.host.clone(), level }),
                    Some(ToDevice::Place { at, relay }) => {
                        (self.place.at, self.place.relay) = (at, relay);
                        self.say(News::Place(self.place.clone()));
                    }
                    Some(ToDevice::Reply { id, error, thread }) => {
                        if let Some(reply) = asked.remove(&id) {
                            let _ = reply.send(error.map_or(Ok(thread), Err));
                        }
                    }
                    Some(_) => {}
                },
                order = self.orders.recv() => match order {
                    None => {
                        client.close().await;
                        return End::Dropped;
                    }
                    Some(Do::Wake) => {}
                    Some(Do::Rest) => {
                        self.awake = false;
                        client.close().await;
                        return End::Resting;
                    }
                    Some(Do::Watch(thread)) => {
                        self.turn_to(thread);
                        if !self.look(&mut client).await {
                            return End::Lost;
                        }
                    }
                    Some(Do::Ask(command, reply)) => match client.ask(command).await {
                        Ok(id) => drop(asked.insert(id, reply)),
                        // It is too long, for example: nothing went out.
                        Err(e) if !client.is_lost() => drop(reply.send(Err(e.to_string()))),
                        // It may have gone out in part.
                        Err(_) => {
                            let _ = reply.send(Err(LOST.into()));
                            return End::Lost;
                        }
                    },
                },
            }
        }
    }

    /// Asks for the thread on show. `false`: the line is lost.
    async fn look(&self, client: &mut Client) -> bool {
        client.ask(Command::Watch { thread: self.thread.clone() }).await.is_ok()
    }

    /// Takes in what is new in the thread on show, and tells of it.
    fn take(&mut self, update: Update) -> anyhow::Result<()> {
        // One may be on its way when the user turns to another thread, or away and back again.
        if self.thread.as_deref() != Some(&update.thread) || (self.view.is_none() && !update.fresh) {
            return Ok(());
        }
        let view = self.view.get_or_insert_default();
        // The message before `from` has more words now.
        let from = update.from - usize::from(!update.append.is_empty() && update.from > 0);
        view.apply(update)?;
        let messages = view.messages[from - view.start..].to_vec();
        let change = Change { info: view.info.clone(), waits: view.waits.clone(), start: view.start as u32, from: from as u32, messages };
        self.say(News::Thread(change));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_update_of_a_thread_that_was_left_is_passed_over() {
        let (tell, mut heard) = mpsc::unbounded_channel();
        let place = Place { id: String::new(), at: vec![], relay: None };
        let mut keeper = Keeper { key: Key::generate(), name: String::new(), place, tell, orders: mpsc::unbounded_channel().1, thread: None, overview: Overview::default(), view: None, awake: true };
        let info = ThreadInfo { id: "t".into(), ..Default::default() };
        let update = |fresh: bool, from| Update { thread: "t".into(), fresh, info: fresh.then(|| info.clone()), waits: None, from, append: String::new(), messages: vec![Message::Error { text: "!".into() }] };
        // Away and back again, before the computer heard of either.
        keeper.turn_to(Some("t".into()));
        keeper.take(update(false, 7)).unwrap();
        assert!(heard.try_recv().is_err());
        keeper.take(update(true, 5)).unwrap();
        keeper.take(update(false, 6)).unwrap();
        let from = |n| match n { News::Thread(c) => (c.start, c.from, c.messages.len()), other => panic!("{other:?}") };
        assert_eq!([heard.try_recv(), heard.try_recv()].map(|n| from(n.unwrap())), [(5, 5, 1), (5, 6, 1)]);
        // One that leaves a hole does not fit.
        assert!(keeper.take(update(false, 9)).is_err());
    }
}
