//! Polaris Link for an app that is not written in Rust (feature `phone`). UniFFI makes the other
//! language's side of what is marked here, in [`wire`](crate::wire) and in [`line`](crate::line);
//! `ios/build-link.sh` does that for the iPhone app.

use crate::book::Key;
use crate::client::Client;
use crate::line::{Line, News};
use crate::ticket::{Place, Ticket};
use crate::wire::{Command, Level};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::runtime::Runtime;
use tokio::task::{AbortHandle, JoinHandle};

const GIVEN_UP: &str = "The pairing was given up.";

/// What went wrong, in words for the user.
#[derive(Debug, uniffi::Error)]
pub enum LinkError {
    Failed { why: String },
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let LinkError::Failed { why } = self;
        f.write_str(why)
    }
}

impl From<anyhow::Error> for LinkError {
    fn from(e: anyhow::Error) -> Self {
        LinkError::Failed { why: e.to_string() }
    }
}

// The app keeps it as it is, and hands it back.
uniffi::custom_type!(Place, String, {
    try_lift: |s| Ok(serde_json::from_str(&s)?),
    lower: |place| serde_json::to_string(&place).unwrap_or_default(),
});

fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        let made = tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("polaris-link").enable_all().build();
        made.expect("the system starts no threads")
    })
}

/// A key for this device: 32 bytes that nobody else may see. Keep it in the keychain.
#[uniffi::export]
pub fn new_key() -> Vec<u8> {
    Key::generate().to_bytes().to_vec()
}

/// Whether this text is a pairing link: a camera sees other codes, too.
#[uniffi::export]
pub fn is_pairing_link(text: &str) -> bool {
    text.parse::<Ticket>().is_ok()
}

/// A computer this device was paired with.
#[derive(Clone, Debug, uniffi::Record)]
pub struct Paired {
    pub host: String,
    pub level: Level,
    pub place: Place,
}

/// Hears the number to show while somebody at the computer has to allow this device.
#[uniffi::export(callback_interface)]
pub trait Waiting: Send + Sync {
    fn number(&self, digits: String);
}

/// Pairs this device with the computer that made a link. Given up here, by [`Pairing::stop`] or by
/// letting go of it, it is given up there. (UniFFI does not tell Rust when a Swift task that waits
/// is cancelled, so this is no plain function. `Pair.swift` makes it one.)
#[derive(uniffi::Object)]
pub struct Pairing {
    work: Mutex<Option<JoinHandle<anyhow::Result<Paired>>>>,
    stop: AbortHandle,
}

#[uniffi::export]
impl Pairing {
    #[uniffi::constructor]
    pub fn new(key_bytes: Vec<u8>, name: String, link: String, waiting: Box<dyn Waiting>) -> Result<Self, LinkError> {
        let (key, ticket) = (Key::from_bytes(&key_bytes)?, link.parse::<Ticket>()?);
        let work = runtime().spawn(async move {
            let (client, _news) = Client::pair(&key, &name, &ticket, |digits| waiting.number(digits.to_owned())).await?;
            let paired = Paired { host: client.host.clone(), level: client.level, place: client.place.clone() };
            client.close().await;
            Ok(paired)
        });
        Ok(Pairing { stop: work.abort_handle(), work: Mutex::new(Some(work)) })
    }

    /// How it went, to be asked once. Takes until somebody at the computer answers.
    pub async fn done(&self) -> Result<Paired, LinkError> {
        let work = self.work.lock().ok().and_then(|mut work| work.take());
        match work {
            Some(work) => match work.await {
                Ok(paired) => Ok(paired?),
                Err(_) => Err(LinkError::Failed { why: GIVEN_UP.into() }),
            },
            None => Err(LinkError::Failed { why: GIVEN_UP.into() }),
        }
    }

    pub fn stop(&self) {
        self.stop.abort();
    }
}

impl Drop for Pairing {
    fn drop(&mut self) {
        self.stop.abort();
    }
}

/// Hears what the computer tells, one thing after the other.
#[uniffi::export(callback_interface)]
pub trait Screen: Send + Sync {
    fn news(&self, news: News);
}

/// The line to one computer: see [`Line`]. Given up, it is closed.
#[derive(uniffi::Object)]
pub struct Computer(Line);

#[uniffi::export]
impl Computer {
    /// `place`: from [`Pairing`], or the last one that came as [`News::Place`].
    #[uniffi::constructor]
    pub fn open(key_bytes: Vec<u8>, name: String, place: Place, screen: Box<dyn Screen>) -> Result<Arc<Self>, LinkError> {
        let key = Key::from_bytes(&key_bytes)?;
        let _here = runtime().enter();
        let (line, mut heard) = Line::open(key, name, place);
        tokio::spawn(async move {
            while let Some(news) = heard.recv().await {
                screen.news(news);
            }
        });
        Ok(Arc::new(Computer(line)))
    }

    /// Has something done, once. A new thread's id comes back.
    pub async fn ask(&self, command: Command) -> Result<Option<String>, LinkError> {
        self.0.ask(command).await.map_err(|why| LinkError::Failed { why })
    }

    /// The thread on show.
    pub fn watch(&self, thread: Option<String>) {
        self.0.watch(thread);
    }

    /// The app goes to the background.
    pub fn rest(&self) {
        self.0.rest();
    }

    /// The app is looked at again, or the user wants it tried now.
    pub fn wake(&self) {
        self.0.wake();
    }
}
