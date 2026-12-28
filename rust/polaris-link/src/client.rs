//! The other device: pairs with a host once, and connects to it from then on.

use crate::book::Key;
use crate::ticket::{Place, Ticket};
use crate::wire::{self, Command, Hello, LONGEST, Level, Request, ToDevice};
use anyhow::{Context, Result, bail};
use iroh::endpoint::{Connection, Endpoint, SendStream};
use std::time::Duration;
use tokio::sync::mpsc;

/// How long to look for the host.
const FIND: Duration = Duration::from_secs(15);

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
        let endpoint = crate::endpoint(key.0.clone(), 0, false).await?;
        let opened = Self::greet(&endpoint, place, hello, waiting).await;
        if opened.is_err() {
            endpoint.close().await;
        }
        opened
    }

    async fn greet(endpoint: &Endpoint, place: &Place, hello: Hello, waiting: impl FnOnce(&str)) -> Result<(Client, mpsc::Receiver<ToDevice>)> {
        // The connection only comes about with the holder of the key in `place`.
        let connection = tokio::time::timeout(FIND, endpoint.connect(place.addr()?, crate::ALPN))
            .await
            .ok()
            .context("The computer does not answer. It must be awake with Polaris open, and on the same network.")??;
        let (mut tx, mut rx) = connection.open_bi().await?;
        wire::write(&mut tx, &hello).await?;
        let mut waiting = Some(waiting);
        let (host, level, at) = loop {
            match wire::read(&mut rx, LONGEST).await? {
                ToDevice::Welcome { host, level, at } => break (host, level, at),
                ToDevice::Refused { why } => bail!("{why}"),
                ToDevice::Waiting => {
                    if let Some(tell) = waiting.take() {
                        tell(&crate::number(&connection)?);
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
        let place = Place { id: place.id.clone(), at };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{Host, HostEvent};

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
