//! What a phone app calls, from the Rust side of it: `cargo test -p polaris-link --features phone`.
#![cfg(feature = "phone")]

mod computer;

use computer::soon;
use polaris_link::line::{News, Standing};
use polaris_link::phone::{Computer, Pairing, Screen, Waiting, is_pairing_link, new_key};
use polaris_link::wire::*;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

struct Digits(UnboundedSender<String>);

impl Waiting for Digits {
    fn number(&self, digits: String) {
        let _ = self.0.send(digits);
    }
}

struct Ear(UnboundedSender<News>);

impl Screen for Ear {
    fn news(&self, news: News) {
        let _ = self.0.send(news);
    }
}

async fn until<T>(news: &mut UnboundedReceiver<News>, mut hit: impl FnMut(News) -> Option<T>) -> T {
    soon(async {
        loop {
            if let Some(found) = hit(news.recv().await.expect("the line was given up")) {
                return found;
            }
        }
    })
    .await
}

fn begin(link: String, key: Vec<u8>) -> (Pairing, UnboundedReceiver<String>) {
    let (tx, digits) = unbounded_channel();
    (Pairing::new(key, "Phone".into(), link, Box::new(Digits(tx))).unwrap(), digits)
}

#[tokio::test]
async fn a_phone_pairs_and_steers() {
    let mut mac = computer::Computer::new("phone").await;
    let link = mac.host().pair().to_string();
    assert!(is_pairing_link(&link) && !is_pairing_link("https://example.com"));
    let key = new_key();
    let (pairing, mut digits) = begin(link, key.clone());
    let ask = mac.asked().await;
    assert_eq!(soon(digits.recv()).await, Some(ask.number));
    mac.host().decide(ask.key, Some(Level::Reply));
    let paired = soon(pairing.done()).await.unwrap();
    assert_eq!((paired.host.as_str(), paired.level), ("Mac mini", Level::Reply));

    let (tx, mut news) = unbounded_channel();
    let line = Computer::open(key, "Phone".into(), paired.place, Box::new(Ear(tx))).unwrap();
    until(&mut news, |n| (n == News::Standing(Standing::Connected { host: "Mac mini".into(), level: Level::Reply })).then_some(())).await;
    let made = soon(line.ask(Command::NewThread { project: "p".into(), text: "hello".into() })).await.unwrap().unwrap();
    line.watch(Some(made.clone()));
    let first = until(&mut news, |n| match n {
        News::Thread(change) => Some(change),
        _ => None,
    });
    let first = first.await;
    assert_eq!((first.info.id, first.start, first.from), (made.clone(), 0, 0));
    assert_eq!(first.messages[0], Message::User { text: "hello".into(), files: vec![], steer: false });
    // Why something was not done comes in words.
    let no = soon(line.ask(Command::Access { thread: made, access: "full".into() })).await.unwrap_err();
    assert!(no.to_string().contains("may not"), "{no}");
}

#[tokio::test]
async fn a_pairing_that_is_given_up_leaves_no_question_at_the_computer() {
    let mut mac = computer::Computer::new("phone-gives-up").await;
    let (pairing, _digits) = begin(mac.host().pair().to_string(), new_key());
    let ask = mac.asked().await;
    pairing.stop();
    assert!(soon(pairing.done()).await.is_err());
    assert_eq!(mac.gave_up().await, ask.key);
    // The app may also just let go of it.
    let (pairing, _digits) = begin(mac.host().pair().to_string(), new_key());
    let ask = mac.asked().await;
    drop(pairing);
    assert_eq!(mac.gave_up().await, ask.key);
    assert!(mac.host().devices().is_empty());
}
