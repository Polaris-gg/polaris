//! The push service: takes notices from the computers its config names, over the same kind of
//! connection as the rest of Polaris Link, and has Apple show one of a few fixed sentences on a
//! phone.

use anyhow::{Context, Result, ensure};
use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use iroh::endpoint::{BindOpts, Endpoint, Incoming, PortmapperConfig, presets};
use iroh::{EndpointId, RelayMode, SecretKey};
use polaris_link::book::Key;
use polaris_link::push::{ALPN, LONGEST, Notice, Reply, UNKNOWN, What};
use polaris_link::wire;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;
use tokio::time::timeout;

/// Apple's servers: the usual one, and the one for apps that Xcode put on a phone.
pub const APPLE: [&str; 2] = ["https://api.push.apple.com", "https://api.sandbox.push.apple.com"];
/// How many notices a computer may send in a minute.
pub const NOTICES: usize = 60;
const MINUTE: Duration = Duration::from_secs(60);
/// How many connections there are at once, strangers' included.
const PLACES: usize = 64;
/// How long a computer may take for each step: to connect, to get its turn, to say its notice and
/// to read the reply.
const STEP: Duration = Duration::from_secs(5);
/// How long Apple may take. With the steps before it, less than a computer waits.
const ANSWER: Duration = Duration::from_secs(8);
/// How long Apple tries to reach a phone that is off. After that it is no news any more.
const FRESH: Duration = Duration::from_secs(600);
/// How long a provider token is used: Apple takes none that is older than an hour, and does not
/// like a new one more often than every 20 minutes.
const PASS: Duration = Duration::from_secs(50 * 60);

/// All that a phone ever shows.
const TITLE: &str = "Polaris";
fn text(what: What) -> &'static str {
    match what {
        What::Approval => "An agent needs your approval.",
        What::Question => "An agent has a question.",
        What::Done => "An agent is done.",
        What::Failed => "An agent ran into an error.",
        What::Test => "Notifications from this computer work.",
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The public keys of the computers it works for.
    pub computers: Vec<String>,
    /// The UDP port it listens at.
    pub port: u16,
    /// The `.p8` file from Apple, and the id Apple gave that key.
    pub key_file: PathBuf,
    pub key_id: String,
    pub team_id: String,
    /// The phone app's bundle id.
    pub topic: String,
}

impl Config {
    /// What is wrong is said in one line.
    pub fn read(file: &Path) -> Result<Config> {
        let name = file.display();
        let text = std::fs::read_to_string(file).with_context(|| format!("{name} cannot be read"))?;
        let config: Config = toml::from_str(&text).map_err(|e| {
            // Something that is missing has no place.
            let before = e.span().filter(|s| s.start > 0).and_then(|s| text.get(..s.start));
            let line = before.map(|b| format!(", line {}", b.matches('\n').count() + 1)).unwrap_or_default();
            anyhow::anyhow!("{name}{line}: {}", e.message().replace('\n', " "))
        })?;
        let id = |s: &str| s.len() == 10 && s.bytes().all(|b| b.is_ascii_alphanumeric());
        ensure!(!config.computers.is_empty(), "{name}: computers is empty, so nobody could send anything");
        ensure!(config.port != 0, "{name}: port is 0");
        ensure!(id(&config.key_id), "{name}: key_id is not the ten letters and digits of a key from Apple");
        ensure!(id(&config.team_id), "{name}: team_id is not the ten letters and digits of a team at Apple");
        ensure!(
            config.topic.contains('.') && config.topic.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'),
            "{name}: topic is not a bundle id such as com.example.polaris"
        );
        Ok(config)
    }
}

/// Reads a key as Apple hands it out: PKCS#8 in a PEM file, for ES256.
fn read_key(file: &Path) -> Result<EcdsaKeyPair> {
    let pem = std::fs::read_to_string(file).with_context(|| format!("key_file {} cannot be read", file.display()))?;
    let key = || {
        let body = pem.split_once("-----BEGIN PRIVATE KEY-----")?.1.split_once("-----END PRIVATE KEY-----")?.0;
        let der = BASE64_STANDARD.decode(body.split_whitespace().collect::<String>()).ok()?;
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &SystemRandom::new()).ok()
    };
    key().with_context(|| format!("key_file {} is not a .p8 key from Apple", file.display()))
}

/// Has TLS done by `ring`, as iroh does. It is "deprecated" for its lack of protection against
/// quantum computers.
#[allow(deprecated)]
fn use_ring() {
    // An error: this was done before.
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn since_1970() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

/// The way to Apple.
struct Apple {
    http: reqwest::Client,
    urls: [String; 2],
    key: EcdsaKeyPair,
    key_id: String,
    team_id: String,
    topic: String,
    /// The provider token, and when it was made.
    pass: Mutex<Option<(Instant, String)>>,
}

impl Apple {
    /// The provider token, a JWT, which says to Apple whose app this is. `expired`: the one that
    /// Apple does not take any more.
    fn pass(&self, now: Instant, expired: Option<&str>) -> Result<String> {
        let mut pass = self.pass.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((made, jwt)) = &*pass
            && now.duration_since(*made) < PASS
            && expired != Some(jwt.as_str())
        {
            return Ok(jwt.clone());
        }
        let part = |v: Value| BASE64_URL_SAFE_NO_PAD.encode(v.to_string());
        let said = format!("{}.{}", part(json!({"alg": "ES256", "kid": self.key_id})), part(json!({"iss": self.team_id, "iat": since_1970().as_secs()})));
        let signature = self.key.sign(&SystemRandom::new(), said.as_bytes()).ok().context("no provider token could be made")?;
        let jwt = format!("{said}.{}", BASE64_URL_SAFE_NO_PAD.encode(signature));
        *pass = Some((now, jwt.clone()));
        Ok(jwt)
    }

    /// Apple's status, and its reason if it is not 200.
    async fn ask(&self, notice: &Notice, pass: &str) -> Result<(u16, String)> {
        let answer = self
            .http
            .post(format!("{}/3/device/{}", self.urls[usize::from(notice.sandbox)], notice.token.as_str()))
            .header("authorization", format!("bearer {pass}"))
            .header("apns-topic", &self.topic)
            .header("apns-push-type", "alert")
            .header("apns-priority", "10")
            .header("apns-expiration", (since_1970() + FRESH).as_secs().to_string())
            .body(json!({"aps": {"alert": {"title": TITLE, "body": text(notice.what)}, "sound": "default"}}).to_string());
        // The address has the phone's token in it, and errors go into the log.
        let answer = answer.send().await.map_err(|e| e.without_url())?;
        let status = answer.status().as_u16();
        let body = answer.bytes().await.map_err(|e| e.without_url())?;
        let reason = serde_json::from_slice::<Value>(&body).ok().and_then(|v| Some(v["reason"].as_str()?.to_owned())).unwrap_or_default();
        Ok((status, reason.chars().filter(char::is_ascii_alphanumeric).take(40).collect()))
    }

    async fn send(&self, notice: &Notice) -> Reply {
        let asked = async {
            let pass = self.pass(Instant::now(), None)?;
            let answer = self.ask(notice, &pass).await?;
            if answer != (403, "ExpiredProviderToken".into()) {
                return Ok(answer);
            }
            self.ask(notice, &self.pass(Instant::now(), Some(&pass))?).await
        };
        let what = notice.what;
        match timeout(ANSWER, asked).await.unwrap_or_else(|_| Err(anyhow::anyhow!("no answer"))) {
            Ok((status, reason)) => {
                println!("{}", format!("{what:?}: {status} {reason}").trim_end());
                match status {
                    200 => Reply::Sent,
                    410 => Reply::Gone,
                    _ => Reply::Failed,
                }
            }
            Err(e) => {
                println!("{what:?}: Apple was not reached: {e:#}");
                Reply::Failed
            }
        }
    }
}

/// When a computer sent its last notices.
#[derive(Default)]
struct Pace(VecDeque<Instant>);

impl Pace {
    /// Whether it may send another one, which counts then.
    fn take(&mut self, now: Instant) -> bool {
        while self.0.front().is_some_and(|t| now.duration_since(*t) >= MINUTE) {
            self.0.pop_front();
        }
        let room = self.0.len() < NOTICES;
        if room {
            self.0.push_back(now);
        }
        room
    }
}

/// Opens the port, for IPv4 and IPv6 (0: any free one). The endpoint talks to nobody by itself.
pub async fn listen(key: &Key, port: u16) -> Result<Endpoint> {
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::from_bytes(&key.to_bytes()))
        .alpns(vec![ALPN.to_vec()])
        .relay_mode(RelayMode::Disabled)
        .portmapper_config(PortmapperConfig::Disabled)
        .bind_addr((Ipv4Addr::UNSPECIFIED, port))?
        // Not every server has it.
        .bind_addr_with_opts((Ipv6Addr::UNSPECIFIED, port), BindOpts::default().set_is_required(false))?;
    endpoint.bind().await.with_context(|| format!("UDP port {port} could not be opened"))
}

pub struct Service {
    /// The computers it works for. Who holds the lock has the computer's turn: only one of its
    /// connections is served at a time.
    computers: HashMap<EndpointId, tokio::sync::Mutex<Pace>>,
    apple: Apple,
}

impl Service {
    /// `urls`: [`APPLE`], except in tests.
    pub fn new(config: Config, urls: [&str; 2]) -> Result<Service> {
        let mut computers = HashMap::new();
        for c in &config.computers {
            let id: EndpointId = c.parse().ok().with_context(|| format!("computers: \"{c}\" is not a public key"))?;
            computers.insert(id, Default::default());
        }
        let key = read_key(&config.key_file)?;
        use_ring();
        let http = reqwest::Client::builder().http2_prior_knowledge().no_proxy().redirect(reqwest::redirect::Policy::none()).connect_timeout(STEP).build()?;
        let apple = Apple { http, urls: urls.map(String::from), key, key_id: config.key_id, team_id: config.team_id, topic: config.topic, pass: Mutex::default() };
        Ok(Service { computers, apple })
    }

    /// Serves computers until `endpoint`, from [`listen`], is closed.
    pub async fn run(self, endpoint: Endpoint) {
        let (service, places) = (Arc::new(self), Arc::new(Semaphore::new(PLACES)));
        while let Some(incoming) = endpoint.accept().await {
            // Nobody takes up a place with an address that is not theirs.
            if !incoming.remote_addr_validated() {
                let _ = incoming.retry();
                continue;
            }
            let Ok(place) = places.clone().try_acquire_owned() else {
                incoming.refuse();
                continue;
            };
            let service = service.clone();
            tokio::spawn(async move {
                // What goes wrong with one connection is that computer's to notice.
                let _ = service.serve(incoming).await;
                drop(place);
            });
        }
    }

    async fn serve(&self, incoming: Incoming) -> Result<()> {
        let connection = timeout(STEP, incoming).await??;
        // The key the connection was made with: nobody else can have it.
        let Some(turn) = self.computers.get(&connection.remote_id()) else {
            connection.close(UNKNOWN.into(), b"unknown");
            return Ok(());
        };
        let mut pace = timeout(STEP, turn.lock()).await?;
        let hear = async {
            let (tx, mut rx) = connection.accept_bi().await?;
            anyhow::Ok((tx, wire::read::<Notice>(&mut rx, LONGEST).await?))
        };
        let (mut tx, notice) = timeout(STEP, hear).await??;
        let reply = if pace.take(Instant::now()) {
            self.apple.send(&notice).await
        } else {
            println!("{:?}: not sent, as the computer sent {NOTICES} in a minute", notice.what);
            Reply::Failed
        };
        drop(pace);
        let answer = async {
            wire::write(&mut tx, &reply).await?;
            tx.finish()?;
            // The computer closes once it has read that.
            connection.closed().await;
            anyhow::Ok(())
        };
        timeout(STEP, answer).await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apple(url: &str) -> Apple {
        use_ring();
        let der = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new()).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, der.as_ref(), &SystemRandom::new()).unwrap();
        Apple { http: reqwest::Client::new(), urls: [url.into(), url.into()], key, key_id: "K".into(), team_id: "T".into(), topic: "t".into(), pass: Mutex::default() }
    }

    #[test]
    fn a_computer_gets_its_notices_back_after_a_minute() {
        let (mut pace, start) = (Pace::default(), Instant::now());
        assert!((0..NOTICES).all(|n| pace.take(start + Duration::from_millis(n as u64))));
        assert!(!pace.take(start + Duration::from_secs(59)));
        assert!(pace.take(start + MINUTE), "the first one is a minute old");
        assert!(!pace.take(start + MINUTE), "the second one is not");
    }

    #[test]
    fn a_provider_token_is_used_for_fifty_minutes() {
        let apple = apple("");
        let (start, minutes) = (Instant::now(), |n: u64| Duration::from_secs(n * 60));
        let first = apple.pass(start, None).unwrap();
        assert_eq!(apple.pass(start + minutes(49), None).unwrap(), first);
        let second = apple.pass(start + minutes(50), None).unwrap();
        assert_ne!(second, first);
        // Two notices hear at the same time that the first one has expired: one new one does.
        assert_eq!(apple.pass(start + minutes(51), Some(&first)).unwrap(), second);
        assert_ne!(apple.pass(start + minutes(51), Some(&second)).unwrap(), second);
    }

    #[tokio::test]
    async fn an_error_does_not_tell_the_log_which_phone() {
        let hex = "0a1b2c3d".repeat(8);
        let notice = Notice { token: hex.clone().try_into().unwrap(), sandbox: false, what: What::Done };
        // Nobody is there.
        let e = apple("http://127.0.0.1:1").ask(&notice, "secret").await.unwrap_err();
        let said = format!("{e:#} {e:?}");
        assert!(!said.contains(&hex) && !said.contains("secret"), "{said}");
    }
}
