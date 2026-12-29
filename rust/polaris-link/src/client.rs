//! The other device: pairs with a host once, and connects to it from then on.

use crate::book::Key;
use crate::relay::Relayed;
use crate::ticket::{Place, Ticket};
use crate::wire::{self, Command, Hello, LONGEST, Level, Nonce, Request, ToDevice};
use anyhow::{Context, Result, bail, ensure};
use iroh::endpoint::{Connection, Endpoint, SendStream};
use std::time::Duration;
use tokio::sync::mpsc;

/// How long to look for the host.
const FIND: Duration = Duration::from_secs(15);

/// The host answered, and does not let this device in: it was removed there, or declined. Trying
/// again does not help. Every other error of [`Client::connect`] may pass.
#[derive(Debug)]
pub struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// A connection to a host that let this device in.
pub struct Client {
    pub host: String,
    pub level: Level,
    /// Where the host is now: to be kept for the next time, as is every [`ToDevice::Place`].
    pub place: Place,
    endpoint: Endpoint,
    connection: Connection,
    tx: SendStream,
    next: u64,
}

impl Client {
    /// Pairs with the host that made `ticket`. `waiting` is called when somebody there has to
    /// allow it, with the six digits to show: the host has to show the same.
    pub async fn pair(key: &Key, name: &str, ticket: &Ticket, waiting: impl FnOnce(&str)) -> Result<(Client, mpsc::Receiver<ToDevice>)> {
        Self::open(key, &ticket.place, Hello { name: name.into(), code: Some(ticket.code.clone()) }, waiting).await
    }

    /// Connects to a host this device was paired with.
    pub async fn connect(key: &Key, name: &str, place: &Place) -> Result<(Client, mpsc::Receiver<ToDevice>)> {
        Self::open(key, place, Hello { name: name.into(), code: None }, |_| {}).await
    }

    async fn open(key: &Key, place: &Place, hello: Hello, waiting: impl FnOnce(&str)) -> Result<(Client, mpsc::Receiver<ToDevice>)> {
        let endpoint = crate::endpoint(key.0.clone(), 0, false, place.relay()).await?;
        let mut leaving = Leaving(Some(endpoint.clone()));
        let opened = Self::greet(&endpoint, place, hello, waiting).await;
        if opened.is_err() {
            endpoint.close().await;
        }
        leaving.0 = None;
        opened
    }

    async fn greet(endpoint: &Endpoint, place: &Place, hello: Hello, waiting: impl FnOnce(&str)) -> Result<(Client, mpsc::Receiver<ToDevice>)> {
        let relayed = crate::relayed(endpoint);
        // The connection only comes about with the holder of the key in `place`.
        let found = tokio::time::timeout(FIND, endpoint.connect(place.addr()?, crate::ALPN)).await;
        let stands = *relayed.borrow();
        let connection = found.ok().context(match stands {
            _ if place.relay().is_none() => "The computer does not answer. It must be awake with Polaris open, and on the same network.",
            Relayed::Refused => "The relay does not take the token this device has. Connect once on the computer's own network to get the new one.",
            Relayed::Away => "Neither the computer nor the relay answers. Is this device online?",
            Relayed::Connected => "The computer does not answer. It must be awake and online, with Polaris open.",
        })??;
        let (mut tx, mut rx) = connection.open_bi().await?;
        wire::write(&mut tx, &hello).await?;
        let (mut waiting, own, mut sealed) = (Some(waiting), crate::nonce(), None);
        let (host, level, at, relay) = loop {
            match wire::read(&mut rx, LONGEST).await? {
                ToDevice::Welcome { host, level, at, relay } => break (host, level, at, relay),
                ToDevice::Refused { why } => bail!(Refused(why)),
                ToDevice::Sealed { seal } if sealed.is_none() => {
                    sealed = Some(seal);
                    wire::write(&mut tx, &Nonce { nonce: own }).await?;
                }
                ToDevice::Waiting { nonce } => {
                    // One that picked its nonce late may have picked it for the number it makes.
                    ensure!(sealed == Some(crate::seal(&connection, &nonce)?), "This computer cannot be trusted: its number was changed. Do not allow the device.");
                    if let Some(tell) = waiting.take() {
                        tell(&crate::number(&connection, &nonce, &own)?);
                    }
                }
                _ => {}
            }
        };
        let (heard, news) = mpsc::channel(64);
        tokio::spawn(async move {
            while let Ok(message) = wire::read(&mut rx, LONGEST).await {
                if heard.send(message).await.is_err() {
                    break;
                }
            }
        });
        let place = Place { id: place.id.clone(), at, relay };
        Ok((Client { host, level, place, endpoint: endpoint.clone(), connection, tx, next: 1 }, news))
    }

    /// Asks the host for something. Returns the number its [`ToDevice::Reply`] carries. If the
    /// connection ends before that comes, it is not known whether it was done.
    pub async fn ask(&mut self, command: Command) -> Result<u64> {
        let id = self.next;
        self.next += 1;
        wire::write(&mut self.tx, &Request { id, command }).await?;
        Ok(id)
    }

    /// Whether the connection is over. If not, a request that failed was never sent.
    pub fn is_lost(&self) -> bool {
        self.connection.close_reason().is_some()
    }

    pub async fn close(self) {
        self.connection.close(0u32.into(), b"bye");
        self.endpoint.close().await;
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // The task that reads would keep it open.
        self.connection.close(0u32.into(), b"bye");
    }
}

/// Says goodbye when nobody waits for the connection any more. Without it the computer would go on
/// asking whether to allow the device, until it has heard nothing for a while.
struct Leaving(Option<Endpoint>);

impl Drop for Leaving {
    fn drop(&mut self) {
        if let (Some(endpoint), Ok(here)) = (self.0.take(), tokio::runtime::Handle::try_current()) {
            here.spawn(async move { endpoint.close().await });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{Host, HostEvent};

    /// A host that goes by what `turn` makes of its nonce once it knows the device's.
    async fn pair_with_a_host_that(turn: fn([u8; 32]) -> [u8; 32]) -> (Result<()>, Option<String>, String) {
        let key = Key::generate();
        let endpoint = crate::endpoint(key.0.clone(), 0, true, None).await.unwrap();
        let addr = endpoint.addr();
        let ticket = Ticket { place: Place { id: addr.id.to_string(), at: addr.ip_addrs().copied().collect(), relay: None }, code: "c".into() };
        let host = async {
            let connection = endpoint.accept().await.unwrap().await.unwrap();
            let (mut tx, mut rx) = connection.accept_bi().await.unwrap();
            let _: Hello = wire::read(&mut rx, 4096).await.unwrap();
            let own = crate::nonce();
            wire::write(&mut tx, &ToDevice::Sealed { seal: crate::seal(&connection, &own).unwrap() }).await.unwrap();
            let device: Nonce = wire::read(&mut rx, 4096).await.unwrap();
            let nonce = turn(own);
            wire::write(&mut tx, &ToDevice::Waiting { nonce }).await.unwrap();
            let _ = wire::write(&mut tx, &ToDevice::Refused { why: "enough".into() }).await;
            connection.closed().await;
            crate::number(&connection, &nonce, &device.nonce).unwrap()
        };
        let mut shown = None;
        let (device, number) = (Key::generate(), |n: &str| shown = Some(n.to_owned()));
        let (paired, theirs) = tokio::time::timeout(FIND, async { tokio::join!(Client::pair(&device, "Phone", &ticket, number), host) }).await.unwrap();
        (paired.map(|_| ()), shown, theirs)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_host_cannot_change_its_mind_about_the_number() {
        let (paired, shown, theirs) = pair_with_a_host_that(|own| own).await;
        assert!(paired.unwrap_err().to_string().contains("enough"));
        assert_eq!(shown, Some(theirs), "an honest one shows the same");

        let (paired, shown, _) = pair_with_a_host_that(|mut own| {
            own[0] ^= 1;
            own
        })
        .await;
        assert!(paired.unwrap_err().to_string().contains("cannot be trusted"));
        assert_eq!(shown, None, "there is no number to compare");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_newer_device_is_told_what_its_host_does_not_know() {
        let dir = std::env::temp_dir().join(format!("polaris-link-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (host, mut events) = Host::start(&dir, "Mac mini").await.unwrap();
        let (key, ticket) = (Key::generate(), host.pair());
        let allow = async {
            while let Some(e) = events.recv().await {
                if let HostEvent::PairAsk(ask) = e {
                    return host.decide(ask.key, Some(Level::Full));
                }
            }
        };
        let (paired, ()) = tokio::join!(Client::pair(&key, "Phone", &ticket, |_| {}), allow);
        let (mut client, mut news) = paired.unwrap();
        for (n, command) in [(1, serde_json::json!({"id": 1, "do": "dance"})), (2, serde_json::json!({"id": 2, "do": "answer", "thread": "t", "ask": "a", "decision": "maybe"}))] {
            wire::write(&mut client.tx, &command).await.unwrap();
            let error = loop {
                match tokio::time::timeout(FIND, news.recv()).await.unwrap().expect("it was cut off") {
                    ToDevice::Reply { id, error, .. } if id == n => break error,
                    _ => {}
                }
            };
            assert!(error.unwrap().contains("does not know"));
        }
        client.close().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
