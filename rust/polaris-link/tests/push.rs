//! Notifications: which devices the computer has told, and what it says of it. The push service is
//! a stand-in: nothing goes to Apple.

mod computer;

use computer::{Computer, soon};
use iroh::RelayMode;
use iroh::endpoint::{Endpoint, presets};
use polaris_link::client::Client;
use polaris_link::push::{self, Notice, Reply, What};
use polaris_link::wire::{self, Command, Level, ToDevice};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::sync::mpsc::Receiver;

/// Notes what it hears, and says what it was told to.
struct Service {
    at: push::Service,
    heard: Arc<Mutex<Vec<Notice>>>,
    /// `None`: that it does not know the computer.
    says: Arc<Mutex<Option<Reply>>>,
    /// It answers only while there is something in here.
    open: Arc<Semaphore>,
}

impl Service {
    async fn new() -> Service {
        let endpoint = Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled).alpns(vec![push::ALPN.to_vec()]).bind().await.unwrap();
        let port = endpoint.bound_sockets().iter().find(|a| a.is_ipv4()).unwrap().port();
        let service = Service {
            at: push::Service::new(&format!("127.0.0.1:{port}"), &endpoint.id().to_string()).unwrap(),
            heard: Arc::default(),
            says: Arc::new(Mutex::new(Some(Reply::Sent))),
            open: Arc::new(Semaphore::new(1)),
        };
        let (heard, says, open) = (service.heard.clone(), service.says.clone(), service.open.clone());
        tokio::spawn(async move {
            while let Some(incoming) = endpoint.accept().await {
                let connection = incoming.await.unwrap();
                let says = *says.lock().unwrap();
                let Some(reply) = says else {
                    connection.close(push::UNKNOWN.into(), b"unknown");
                    continue;
                };
                let (mut tx, mut rx) = connection.accept_bi().await.unwrap();
                let notice = wire::read(&mut rx, push::LONGEST).await.unwrap();
                heard.lock().unwrap().push(notice);
                let _pass = open.acquire().await.unwrap();
                wire::write(&mut tx, &reply).await.unwrap();
                connection.closed().await;
            }
        });
        service
    }

    fn heard(&self) -> Vec<Notice> {
        std::mem::take(&mut self.heard.lock().unwrap())
    }
}

/// The device wants notifications, or no more of them.
async fn want((client, news): &mut (Client, Receiver<ToDevice>), token: Option<&str>) -> Result<(), String> {
    let n = client.ask(Command::Notify { token: token.map(Into::into), sandbox: true }).await.unwrap();
    soon(async {
        loop {
            match news.recv().await.expect("the connection ended") {
                ToDevice::Reply { id, error, .. } if id == n => return error.map_or(Ok(()), Err),
                _ => {}
            }
        }
    })
    .await
}

async fn left(mac: &Computer) {
    soon(async { while !mac.host().online().is_empty() { tokio::time::sleep(Duration::from_millis(5)).await } }).await;
}

fn token(byte: &str) -> String {
    byte.repeat(32)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_is_told_while_it_is_not_connected() {
    let (mut mac, service) = (Computer::new("push").await, Service::new().await);
    mac.host().set_push(Some(service.at.clone())).unwrap();
    // One that may only look wants them, and another one that may do everything does not.
    let (key, client, news) = mac.pair(Level::View).await;
    let (_, other, _news) = mac.pair(Level::Full).await;
    let mut phone = (client, news);
    want(&mut phone, Some(&token("AB"))).await.unwrap();
    other.close().await;

    let host = mac.host().clone();
    assert_eq!(soon(host.notify(What::Approval, false)).await.unwrap(), [], "it sees that by itself");
    assert_eq!(service.heard(), []);
    assert_eq!(soon(host.notify(What::Test, true)).await.unwrap(), [("Phone".into(), Reply::Sent)]);
    assert_eq!(service.heard()[0].what, What::Test);

    phone.0.close().await;
    left(&mac).await;
    assert_eq!(soon(host.notify(What::Approval, false)).await.unwrap(), [("Phone".into(), Reply::Sent)]);
    let notice = Notice { token: token("ab").try_into().unwrap(), sandbox: true, what: What::Approval };
    assert_eq!(service.heard(), [notice], "that is all it hears");

    // Until the phone does not want them any more.
    let mut phone = soon(Client::connect(&key, "Phone", &host.place())).await.unwrap();
    want(&mut phone, None).await.unwrap();
    phone.0.close().await;
    left(&mac).await;
    assert_eq!(soon(host.notify(What::Done, true)).await.unwrap(), []);
    assert_eq!((service.heard(), host.devices().iter().any(|d| d.phone.is_some())), (vec![], false));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_that_is_gone_is_forgotten_but_not_the_one_after_it() {
    let (mut mac, service) = (Computer::new("gone").await, Service::new().await);
    let host = mac.host().clone();
    host.set_push(Some(service.at.clone())).unwrap();
    let (_, client, news) = mac.pair(Level::Reply).await;
    let mut phone = (client, news);
    let kept = || host.devices()[0].phone.as_ref().map(|p| p.token.as_str().to_owned());
    *service.says.lock().unwrap() = Some(Reply::Gone);
    let gone = [("Phone".to_owned(), Reply::Gone)];

    want(&mut phone, Some(&token("01"))).await.unwrap();
    assert_eq!(soon(host.notify(What::Done, true)).await.unwrap(), gone);
    assert_eq!(kept(), None);

    // While Apple still thinks about it, the phone comes with another one.
    want(&mut phone, Some(&token("02"))).await.unwrap();
    let closed = service.open.acquire().await.unwrap();
    service.heard();
    let telling = tokio::spawn(host.notify(What::Done, true));
    soon(async { while service.heard.lock().unwrap().is_empty() { tokio::time::sleep(Duration::from_millis(5)).await } }).await;
    want(&mut phone, Some(&token("03"))).await.unwrap();
    drop(closed);
    assert_eq!(soon(telling).await.unwrap().unwrap(), gone);
    assert_eq!(kept(), Some(token("03")));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_missing_is_said() {
    let (mut mac, service) = (Computer::new("missing").await, Service::new().await);
    let host = mac.host().clone();
    let (_, client, news) = mac.pair(Level::Full).await;
    let mut phone = (client, news);
    assert!(want(&mut phone, Some("a phone")).await.unwrap_err().contains("not a phone's token"));
    assert!(host.devices()[0].phone.is_none());

    // The phone need not ask again once there is a service.
    assert!(want(&mut phone, Some(&token("ab"))).await.unwrap_err().contains("no push service yet"));
    assert_eq!(want(&mut phone, None).await, Ok(()), "to want none is fine");
    let _ = want(&mut phone, Some(&token("ab"))).await;
    assert_eq!(soon(host.notify(What::Test, true)).await.unwrap(), []);
    host.set_push(Some(service.at.clone())).unwrap();
    assert_eq!(soon(host.notify(What::Test, true)).await.unwrap(), [("Phone".into(), Reply::Sent)]);

    *service.says.lock().unwrap() = None;
    let why = soon(host.notify(What::Test, true)).await.unwrap_err();
    assert!(why.to_string().contains("does not know this computer"), "{why:#}");
}
