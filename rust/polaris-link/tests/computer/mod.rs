//! A computer for devices to connect to, over real connections on this one. The app and its
//! agents are the stand-in.

// Each file of tests uses a part of it.
#![allow(dead_code)]

#[path = "../stand_in/mod.rs"]
pub mod stand_in;

use polaris_link::book::{Book, Key};
use polaris_link::client::Client;
use polaris_link::host::{Host, HostEvent, PairAsk};
use polaris_link::relay::Relay;
use polaris_link::wire::*;
use stand_in::App;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{Receiver, UnboundedReceiver, UnboundedSender, unbounded_channel};

pub struct Dir(pub PathBuf);

impl Dir {
    pub fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("polaris-link-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub async fn soon<T>(f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), f).await.expect("took too long")
}

pub struct Computer {
    /// `None`: Polaris is closed there.
    on: Option<Arc<Host>>,
    pub app: Arc<Mutex<App>>,
    asks: (UnboundedSender<PairAsk>, UnboundedReceiver<PairAsk>),
    /// Those that gave up while they waited to be allowed.
    gave_up: (UnboundedSender<u64>, UnboundedReceiver<u64>),
    /// The agents write a word at each look while this is so.
    pub writing: Arc<Mutex<bool>>,
    dir: Dir,
}

impl Computer {
    pub async fn new(name: &str) -> Computer {
        Computer::with(name, None).await
    }

    pub async fn with(name: &str, relay: Option<Relay>) -> Computer {
        let dir = Dir::new(name);
        // A port of its own: the tests run side by side, and devices are to find it again.
        let port = std::net::UdpSocket::bind("0.0.0.0:0").unwrap().local_addr().unwrap().port();
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("devices.json"), format!(r#"{{"port":{port}}}"#)).unwrap();
        Book::open(&dir.0).unwrap().set_relay(relay).unwrap();
        let mut computer = Computer { on: None, app: Arc::new(Mutex::new(App::new())), asks: unbounded_channel(), gave_up: unbounded_channel(), writing: Arc::new(Mutex::new(true)), dir };
        computer.open().await;
        computer
    }

    /// Polaris is opened there.
    pub async fn open(&mut self) {
        let (host, mut events) = Host::start(&self.dir.0, "Mac mini").await.unwrap();
        let host = Arc::new(host);
        tokio::spawn({
            let (host, app, writing) = (Arc::downgrade(&host), self.app.clone(), self.writing.clone());
            let (ask, gave_up) = (self.asks.0.clone(), self.gave_up.0.clone());
            async move {
                loop {
                    let event = tokio::time::timeout(Duration::from_millis(20), events.recv()).await;
                    let Some(host) = host.upgrade() else { break };
                    let mut app = app.lock().unwrap();
                    match event {
                        Ok(None) => break,
                        Ok(Some(e)) => match app.take(e) {
                            Some(HostEvent::PairAsk(a)) => drop(ask.send(a)),
                            Some(HostEvent::PairGone(key)) => drop(gave_up.send(key)),
                            _ => {}
                        },
                        Err(_) if *writing.lock().unwrap() => drop(app.work()),
                        Err(_) => {}
                    }
                    app.show(&host);
                }
            }
        });
        self.on = Some(host);
    }

    /// Polaris is closed there.
    pub async fn close(&mut self) {
        let host = Arc::downgrade(&self.on.take().expect("it is open"));
        // Its loop may still have it for a moment.
        soon(async { while host.strong_count() > 0 { tokio::time::sleep(Duration::from_millis(5)).await } }).await;
    }

    pub fn host(&self) -> &Arc<Host> {
        self.on.as_ref().expect("it is open")
    }

    pub async fn asked(&mut self) -> PairAsk {
        soon(self.asks.1.recv()).await.unwrap()
    }

    pub async fn gave_up(&mut self) -> u64 {
        soon(self.gave_up.1.recv()).await.unwrap()
    }

    /// Pairs a new device.
    pub async fn pair(&mut self, level: Level) -> (Key, Client, Receiver<ToDevice>) {
        let (key, ticket, host) = (Key::generate(), self.host().pair(), self.host().clone());
        let device = Client::pair(&key, "Phone", &ticket, |_| {});
        let allow = async { host.decide(self.asked().await.key, Some(level)) };
        let (paired, ()) = soon(async { tokio::join!(device, allow) }).await;
        let (client, news) = paired.unwrap();
        (key, client, news)
    }
}
