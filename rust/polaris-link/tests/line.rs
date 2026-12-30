//! The line of a phone: it is kept up, and what it tells an app adds up to what the computer has.

mod computer;

use computer::{Computer, soon};
use polaris_link::line::{Line, News, Standing};
use polaris_link::wire::*;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

/// A phone app: it puts together what its line tells.
struct Phone {
    line: Line,
    news: UnboundedReceiver<News>,
    /// How the line stood, one after the other.
    stood: Vec<Standing>,
    overview: Overview,
    view: View,
    gone: Option<String>,
}

impl Phone {
    /// One that was paired with `mac` before.
    async fn new(mac: &mut Computer, level: Level) -> Phone {
        let (key, client, _) = mac.pair(level).await;
        let place = client.place.clone();
        client.close().await;
        let (line, news) = Line::open(key, "Phone".into(), place);
        let mut phone = Phone { line, news, stood: vec![], overview: Overview::default(), view: View::default(), gone: None };
        phone.until(Phone::connected).await;
        phone
    }

    fn take(&mut self, news: News) {
        match news {
            News::Standing(s) => self.stood.push(s),
            News::Place(_) => {}
            News::Overview(o) => self.overview = o,
            News::Thread(c) => {
                let mut messages = std::mem::take(&mut self.view.messages);
                // As a phone does it: what is there stays as it is.
                if c.info.id == self.view.info.id && c.start as usize == self.view.start && c.from as usize <= self.view.end() + messages.len() {
                    messages.truncate((c.from - c.start) as usize);
                } else {
                    assert_eq!(c.from, c.start, "nothing is missing in front of it");
                    messages.clear();
                }
                messages.extend(c.messages);
                self.view = View { info: c.info, waits: c.waits, start: c.start as usize, messages };
            }
            News::Earlier { thread, start, messages } => self.view.apply_earlier(&thread, start as usize, messages).unwrap(),
            News::Gone { thread } => self.gone = Some(thread),
        }
    }

    async fn until(&mut self, done: impl Fn(&Phone) -> bool) {
        soon(async {
            while !done(self) {
                let news = self.news.recv().await.expect("the line was given up");
                self.take(news);
            }
        })
        .await;
    }

    fn connected(&self) -> bool {
        matches!(self.stood.last(), Some(Standing::Connected { .. }))
    }

    fn words(&self) -> usize {
        match self.view.messages.last() {
            Some(Message::Assistant { text }) => text.split(' ').count(),
            _ => 0,
        }
    }
}

fn send(text: &str) -> Command {
    Command::Send { thread: "t0".into(), text: text.into(), steer: false }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_comes_back_by_itself_in_the_middle_of_a_reply() {
    let mut mac = Computer::new("line").await;
    let mut phone = Phone::new(&mut mac, Level::Reply).await;
    phone.line.watch(Some("t0".into()));
    assert_eq!(phone.line.ask(send("hello")).await, Ok(None));
    phone.until(|p| p.words() > 3).await;
    let half = phone.words();

    // Polaris is closed there, and opened again. Meanwhile nothing can be asked for.
    mac.close().await;
    phone.stood.clear();
    phone.until(|p| !p.stood.is_empty()).await;
    let away = phone.line.ask(send("lost")).await.unwrap_err();
    assert!(away.contains("not connected"), "{away}");
    mac.open().await;
    // The user does not want to wait for the next try.
    phone.line.wake();
    phone.until(Phone::connected).await;
    phone.until(|p| p.view.info.status == Status::Done).await;
    assert!(phone.words() > half);
    let app = mac.app.lock().unwrap();
    assert_eq!(phone.view.messages, app.threads[0].messages, "it is all there, once");
    assert_eq!(app.did, [send("hello")], "what was asked for while it was away is not done later");
}

#[tokio::test(flavor = "multi_thread")]
async fn it_is_tried_again_without_being_asked_to() {
    let mut mac = Computer::new("tries").await;
    let mut phone = Phone::new(&mut mac, Level::View).await;
    mac.close().await;
    phone.until(|p| !p.connected()).await;
    mac.open().await;
    phone.until(Phone::connected).await;
}

// Holding the lock over the wait is the point: that is what the stuck app does.
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread")]
async fn who_asked_hears_that_the_line_was_lost() {
    let mut mac = Computer::new("midway").await;
    let phone = Phone::new(&mut mac, Level::Reply).await;
    // The app there is stuck: the message comes in, and no answer goes out.
    let app = mac.app.clone();
    let stuck = app.lock().unwrap();
    let asked = async {
        let mut asked = std::pin::pin!(phone.line.ask(send("hello")));
        assert!(tokio::time::timeout(Duration::from_millis(300), &mut asked).await.is_err());
        mac.host().stop();
        soon(asked).await
    };
    let said = asked.await.unwrap_err();
    drop(stuck);
    assert!(said.contains("lost before the computer answered"), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_device_stops_trying() {
    let mut mac = Computer::new("out").await;
    let mut phone = Phone::new(&mut mac, Level::Full).await;
    let id = mac.host().devices()[0].id.clone();
    // Its level first: it hears of that at once.
    mac.host().set_level(&id, Level::View).unwrap();
    phone.until(|p| p.stood.last() == Some(&Standing::Connected { host: "Mac mini".into(), level: Level::View })).await;
    assert!(phone.line.ask(send("hello")).await.unwrap_err().contains("may not"));

    mac.host().remove(&id).unwrap();
    let out = |p: &Phone| matches!(p.stood.last(), Some(Standing::Out { why }) if why.contains("not paired"));
    phone.until(out).await;
    assert!(tokio::time::timeout(Duration::from_secs(3), phone.news.recv()).await.is_err(), "it leaves the computer alone");
    // Unless the user wants it.
    phone.stood.clear();
    phone.line.wake();
    phone.until(out).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn it_lets_go_while_nobody_looks() {
    let mut mac = Computer::new("rest").await;
    let mut phone = Phone::new(&mut mac, Level::Reply).await;
    phone.line.watch(Some("t0".into()));
    phone.until(|p| p.view.info.title == "First thread").await;
    phone.line.rest();
    phone.until(|p| p.stood.last() == Some(&Standing::Resting)).await;
    soon(async { while !mac.host().online().is_empty() { tokio::time::sleep(Duration::from_millis(10)).await } }).await;
    // Something happens there meanwhile.
    mac.app.lock().unwrap().thread("t0").unwrap().messages.push(Message::Error { text: "It broke".into() });
    phone.line.wake();
    phone.until(|p| p.view.messages.len() == 1).await;
    assert!(phone.connected());
}

#[tokio::test(flavor = "multi_thread")]
async fn turning_from_thread_to_thread_mixes_nothing_up() {
    let mut mac = Computer::new("turn").await;
    let mut phone = Phone::new(&mut mac, Level::Reply).await;
    let other = phone.line.ask(Command::NewThread { project: "p".into(), text: "second".into() }).await.unwrap().expect("its id");
    phone.line.ask(send("first")).await.unwrap();
    // Both threads write, and the user cannot decide.
    for i in 0..30 {
        phone.line.watch(Some(if i % 2 == 0 { "t0".into() } else { other.clone() }));
        if i % 3 == 0 {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }
    phone.line.watch(Some("t0".into()));
    phone.until(|p| p.view.info.id == "t0" && p.view.info.status == Status::Done).await;
    assert_eq!(phone.view.messages, mac.app.lock().unwrap().threads[0].messages);

    phone.line.watch(Some("nowhere".into()));
    phone.until(|p| p.gone.is_some()).await;
    assert_eq!(phone.gone.as_deref(), Some("nowhere"));
}

#[tokio::test(flavor = "multi_thread")]
async fn earlier_messages_come_when_asked_for() {
    let mut mac = Computer::new("before").await;
    let long = |i: usize| Message::Assistant { text: format!("{i} {}", "x".repeat(4000)) };
    mac.app.lock().unwrap().thread("t0").unwrap().messages = (0..150).map(long).collect();
    let mut phone = Phone::new(&mut mac, Level::View).await;
    phone.line.watch(Some("t0".into()));
    phone.until(|p| p.view.start > 0).await;
    while phone.view.start > 0 {
        let start = phone.view.start;
        phone.line.ask(Command::Earlier).await.unwrap();
        phone.until(|p| p.view.start < start).await;
    }
    assert_eq!(phone.view.messages, (0..150).map(long).collect::<Vec<_>>());
}
