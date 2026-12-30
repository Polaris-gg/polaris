//! Devices that cannot reach the computer directly, and a relay of our own, which runs here too.

mod computer;

use computer::{Computer, soon};
use iroh_relay::server::{Access, AccessControl, ClientRequest, RelayConfig, Server, ServerConfig};
use polaris_link::book::Key;
use polaris_link::client::Client;
use polaris_link::line::{Line, News};
use polaris_link::relay::{Relay, Relayed};
use polaris_link::ticket::Place;
use polaris_link::wire::*;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TOKEN: &str = "right-token";
const WRONG: &str = "wrong-token";

/// Lets in who has the token, as the server's own `access.shared_token` does. Keeps who asked, and
/// whether they came in.
#[derive(Debug, Default)]
struct Door(Mutex<Vec<(String, bool)>>);

impl AccessControl for Door {
    async fn on_connect(&self, request: &ClientRequest) -> Access {
        let right = request.auth_token().as_deref() == Some(TOKEN);
        self.0.lock().unwrap().push((request.endpoint_id().to_string(), right));
        if right { Access::Allow } else { Access::Deny { reason: None } }
    }
}

struct Post {
    server: Server,
    door: Arc<Door>,
}

impl Post {
    async fn new() -> Post {
        let door = Arc::new(Door::default());
        let mut relay = RelayConfig::new((Ipv4Addr::LOCALHOST, 0));
        relay.access = door.clone();
        let mut config = ServerConfig::default();
        config.relay = Some(relay);
        Post { server: Server::spawn(config).await.unwrap(), door }
    }

    fn relay(&self, token: &str) -> Option<Relay> {
        Some(Relay::new(&format!("http://{}", self.server.http_addr().unwrap()), token).unwrap())
    }

    /// Who asked to come in, each once, and whether they did.
    fn seen(&self) -> Vec<(String, bool)> {
        let mut seen = self.door.0.lock().unwrap().clone();
        seen.sort();
        seen.dedup();
        seen
    }
}

/// Addresses at which there is nobody.
fn nowhere() -> Vec<SocketAddr> {
    vec!["127.0.0.1:1".parse().unwrap()]
}

async fn until(mac: &Computer, relayed: Relayed) {
    soon(async { while mac.host().relayed() != relayed { tokio::time::sleep(Duration::from_millis(20)).await } }).await;
}

/// Whether a device gets to the computer within a few seconds.
async fn gets_there(key: &Key, place: &Place) -> bool {
    tokio::time::timeout(Duration::from_secs(4), Client::connect(key, "Phone", place)).await.is_ok_and(|r| r.is_ok())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_is_elsewhere_comes_in_through_the_relay() {
    let post = Post::new().await;
    let mut mac = Computer::with("relay", post.relay(TOKEN)).await;
    until(&mac, Relayed::Connected).await;
    let (host, key) = (mac.host().clone(), Key::generate());

    // It is paired that way, too.
    let mut ticket = host.pair().to_string().parse::<polaris_link::ticket::Ticket>().unwrap();
    assert_eq!(ticket.place.relay, post.relay(TOKEN));
    ticket.place.at = nowhere();
    let allow = async { host.decide(mac.asked().await.key, Some(Level::Reply)) };
    let (paired, ()) = soon(async { tokio::join!(Client::pair(&key, "Phone", &ticket, |_| {}), allow) }).await;
    let (client, _news) = paired.unwrap();
    let known = client.place.clone();
    assert_eq!((&known, known.at.is_empty()), (&host.place(), false), "it hears of all addresses, and of the relay");
    client.close().await;
    let mut both = [host.place().id, host.devices()[0].id.clone()].map(|id| (id, true));
    both.sort();
    assert_eq!(post.seen(), both);

    let away = Place { at: nowhere(), ..known };
    assert!(gets_there(&key, &away).await);
    assert!(!gets_there(&key, &Place { relay: None, ..away }).await, "there was no other way");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_direct_way_is_taken_where_there_is_one() {
    let post = Post::new().await;
    let mut mac = Computer::with("direct", post.relay(TOKEN)).await;
    until(&mac, Relayed::Connected).await;
    let (key, client, _news) = mac.pair(Level::View).await;
    client.close().await;
    let passed = || post.server.metrics().server.send_packets_recv.get();
    let before = passed();
    let place = Place { at: nowhere(), ..mac.host().place() };
    let (mut client, mut news) = soon(Client::connect(&key, "Phone", &place)).await.unwrap();
    assert!(passed() > before, "they meet at the relay");
    // From there they find it by themselves. Forty questions and answers are 80 packets or more. A
    // first try that comes to nothing is followed by another one only some time later.
    let found = async {
        loop {
            let before = passed();
            for _ in 0..40 {
                let n = client.ask(Command::Watch { thread: None }).await.unwrap();
                while !matches!(news.recv().await.expect("the connection ended"), ToDevice::Reply { id, .. } if id == n) {}
            }
            if passed() - before < 10 {
                break;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(90), found).await.expect("the direct way was not found");
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_gets_through_the_relay_without_its_token() {
    let post = Post::new().await;
    let mut mac = Computer::with("token", post.relay(TOKEN)).await;
    let mut other = Computer::with("wrong", post.relay(WRONG)).await;
    until(&mac, Relayed::Connected).await;
    until(&other, Relayed::Refused).await;
    // It is called again and again, which is no news.
    for _ in 0..150 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(other.host().relayed(), Relayed::Refused);
    }
    // Directly, both can be reached.
    let (key, client, _news) = mac.pair(Level::View).await;
    client.close().await;
    let (key_of_other, client, _news) = other.pair(Level::View).await;
    client.close().await;
    let refused = |id: &str| post.seen().contains(&(id.to_owned(), false)) && !post.seen().contains(&(id.to_owned(), true));
    assert!(refused(&other.host().place().id));

    post.door.0.lock().unwrap().clear();
    let wrong = Place { at: nowhere(), relay: post.relay(WRONG), ..mac.host().place() };
    let right = Place { at: nowhere(), relay: post.relay(TOKEN), ..other.host().place() };
    let (a, b) = tokio::join!(Client::connect(&key, "Phone", &wrong), Client::connect(&key_of_other, "Phone", &right));
    let [a, b] = [a, b].map(|r| format!("{:?}", r.err().expect("it got through")));
    assert!(a.contains("does not take the token") && b.contains("must be awake and online"), "{a} {b}");
    assert!(![a, b].iter().any(|e| e.contains(TOKEN) || e.contains(WRONG)), "no token in an error");
    assert!(refused(&mac.host().devices()[0].id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_is_not_in_the_place_is_not_asked() {
    let post = Post::new().await;
    let mut mac = Computer::with("unasked", post.relay(TOKEN)).await;
    let plain = Computer::new("plain").await;
    let asked = |id: &str| post.seen().iter().any(|(i, _)| i == id);
    let (key, client, _news) = mac.pair(Level::View).await;
    let device = mac.host().devices()[0].id.clone();
    // With it in the place, it is asked at once, although the direct way works.
    soon(async { while !asked(&device) { tokio::time::sleep(Duration::from_millis(20)).await } }).await;
    client.close().await;

    post.door.0.lock().unwrap().clear();
    let place = Place { relay: None, ..mac.host().place() };
    let (client, _news) = soon(Client::connect(&key, "Phone", &place)).await.unwrap();
    assert_eq!(client.place, mac.host().place(), "it hears of the relay, for the next time");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!asked(&device) && !asked(&plain.host().place().id));
    assert_eq!((plain.host().place().relay, plain.host().relayed()), (None, Relayed::Away));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connected_device_hears_of_another_relay() {
    let mut mac = Computer::new("another").await;
    let (key, client, _news) = mac.pair(Level::View).await;
    assert_eq!(client.place.relay, None);
    let place = client.place.clone();
    client.close().await;
    let (_line, mut news) = Line::open(key, "Phone".into(), place);
    let mut next = async || {
        soon(async {
            loop {
                if let News::Place(p) = news.recv().await.expect("the line was given up") {
                    return p;
                }
            }
        })
        .await
    };
    assert_eq!(next().await.relay, None);
    let relay = Relay::new("https://relay.example.com", TOKEN).unwrap();
    mac.host().set_relay(Some(relay.clone())).unwrap();
    assert_eq!(next().await, Place { relay: Some(relay.clone()), ..mac.host().place() });
    // The computer has it after its next start.
    mac.close().await;
    mac.open().await;
    assert_eq!(mac.host().place().relay, Some(relay));
    while next().await != mac.host().place() {}
    mac.host().set_relay(None).unwrap();
    while next().await.relay.is_some() {}
}
