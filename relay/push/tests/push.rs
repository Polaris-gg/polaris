//! The service and computers, over real connections on this computer. Apple is a stand-in: nothing
//! goes out.

use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use iroh::EndpointAddr;
use iroh::endpoint::Endpoint;
use polaris_link::book::Key;
use polaris_link::push::{self, Notice, Reply, What};
use polaris_link::wire;
use polaris_push::{Config, NOTICES, Service, listen};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, UnparsedPublicKey};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("polaris-push-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn soon<T>(f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), f).await.expect("took too long")
}

struct Heard {
    path: String,
    headers: http::HeaderMap,
    body: Vec<u8>,
}

impl Heard {
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).unwrap_or_else(|| panic!("no {name}")).to_str().unwrap()
    }
}

/// Apple: notes what it hears, and says what it was told to, or else 200.
#[derive(Clone, Default)]
struct Apple {
    heard: Arc<Mutex<Vec<Heard>>>,
    says: Arc<Mutex<VecDeque<(u16, &'static str)>>>,
    /// How many ask it something right now, and the most that ever did.
    busy: Arc<Mutex<(usize, usize)>>,
}

impl Apple {
    async fn listen(&self) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let apple = self.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let apple = apple.clone();
                tokio::spawn(async move {
                    let mut connection = h2::server::handshake(socket).await.unwrap();
                    while let Some(Ok((request, mut respond))) = connection.accept().await {
                        let apple = apple.clone();
                        tokio::spawn(async move {
                            let (head, mut from) = request.into_parts();
                            assert_eq!(head.method, "POST");
                            {
                                let mut busy = apple.busy.lock().unwrap();
                                busy.0 += 1;
                                busy.1 = busy.1.max(busy.0);
                            }
                            let mut body = vec![];
                            while let Some(chunk) = from.data().await {
                                body.extend_from_slice(&chunk.unwrap());
                            }
                            tokio::time::sleep(Duration::from_millis(20)).await;
                            apple.busy.lock().unwrap().0 -= 1;
                            apple.heard.lock().unwrap().push(Heard { path: head.uri.path().into(), headers: head.headers, body });
                            let (status, reason) = apple.says.lock().unwrap().pop_front().unwrap_or((200, ""));
                            let body = if reason.is_empty() { String::new() } else { json!({"reason": reason}).to_string() };
                            let mut to = respond.send_response(http::Response::builder().status(status).body(()).unwrap(), false).unwrap();
                            to.send_data(bytes::Bytes::from(body), true).unwrap();
                        });
                    }
                });
            }
        });
        url
    }

    fn say(&self, says: &[(u16, &'static str)]) {
        self.says.lock().unwrap().extend(says);
    }

    fn heard(&self) -> Vec<Heard> {
        std::mem::take(&mut self.heard.lock().unwrap())
    }
}

/// A key file laid out as Apple's are, where ring's own leave out the curve inside the key, and
/// the public key to it.
fn key_file(dir: &Path) -> (PathBuf, Vec<u8>) {
    let ring = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new()).unwrap();
    let ring = ring.as_ref();
    let curve = [0xa0, 0x0a, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
    let der = [&[0x30, 0x81, 0x93][..], &ring[3..27], &[0x04, 0x79, 0x30, 0x77], &ring[31..68], &curve, &ring[68..]].concat();
    let text = BASE64_STANDARD.encode(der);
    assert!(text.starts_with("MIGTAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBHkwdwIBAQQg"), "Apple's start like this");
    let lines: Vec<_> = text.as_bytes().chunks(64).map(|l| std::str::from_utf8(l).unwrap()).collect();
    let file = dir.join("AuthKey.p8");
    std::fs::write(&file, format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----", lines.join("\n"))).unwrap();
    (file, ring[73..].to_vec())
}

fn public(key: &Key) -> String {
    iroh::SecretKey::from_bytes(&key.to_bytes()).public().to_string()
}

fn config(computer: &str, port: u16, key: &Path) -> String {
    format!("computers = [\"{computer}\"]\nport = {port}\nkey_file = {key:?}\nkey_id = \"ABC123DEFG\"\nteam_id = \"DEF123GHIJ\"\ntopic = \"com.example.polaris\"\n")
}

struct Setup {
    apple: Apple,
    sandbox: Apple,
    /// One the service works for.
    computer: Endpoint,
    service: push::Service,
    at: EndpointAddr,
    public: Vec<u8>,
    _dir: Dir,
}

impl Setup {
    async fn new(name: &str) -> Setup {
        let dir = Dir::new(name);
        let (key, public) = key_file(&dir.0);
        let computer = listen(&Key::generate(), 0).await.unwrap();
        let file = dir.0.join("polaris-push.toml");
        std::fs::write(&file, config(&computer.id().to_string(), 47812, &key)).unwrap();
        let (apple, sandbox) = (Apple::default(), Apple::default());
        let urls = [apple.listen().await, sandbox.listen().await];
        let service = Service::new(Config::read(&file).unwrap(), [&urls[0], &urls[1]]).unwrap();
        let endpoint = listen(&Key::generate(), 0).await.unwrap();
        let port = endpoint.bound_sockets().iter().find(|a| a.is_ipv4()).unwrap().port();
        let at = EndpointAddr::new(endpoint.id()).with_ip_addr(([127, 0, 0, 1], port).into());
        let written = push::Service::new(&format!("127.0.0.1:{port}"), &endpoint.id().to_string()).unwrap();
        tokio::spawn(service.run(endpoint));
        Setup { apple, sandbox, computer, service: written, at, public, _dir: dir }
    }

    async fn send(&self, notice: &Notice) -> anyhow::Result<Reply> {
        soon(push::send(&self.computer, &self.service, notice)).await
    }

    /// Checks the provider token as Apple does, and gives what it says.
    fn pass(&self, heard: &Heard) -> (Value, Value) {
        let jwt = heard.header("authorization").strip_prefix("bearer ").unwrap();
        let (said, signature) = jwt.rsplit_once('.').unwrap();
        let bytes = |s: &str| BASE64_URL_SAFE_NO_PAD.decode(s).unwrap();
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &self.public).verify(said.as_bytes(), &bytes(signature)).expect("not signed with the key");
        let (head, claims) = said.split_once('.').unwrap();
        (serde_json::from_slice(&bytes(head)).unwrap(), serde_json::from_slice(&bytes(claims)).unwrap())
    }
}

fn notice(what: What) -> Notice {
    Notice { token: "0a1b2c3d".repeat(8).try_into().unwrap(), sandbox: false, what }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notice_becomes_a_fixed_sentence() {
    let s = Setup::new("sentences").await;
    let all = [
        (What::Approval, "An agent needs your approval."),
        (What::Question, "An agent has a question."),
        (What::Done, "An agent is done."),
        (What::Failed, "An agent ran into an error."),
        (What::Test, "Notifications from this computer work."),
    ];
    let mut passes = vec![];
    for (what, text) in all {
        assert_eq!(s.send(&notice(what)).await.unwrap(), Reply::Sent);
        let all = s.apple.heard();
        let [heard] = &all[..] else { panic!("not once") };
        assert_eq!(heard.path, format!("/3/device/{}", "0a1b2c3d".repeat(8)));
        assert_eq!(heard.header("apns-topic"), "com.example.polaris");
        assert_eq!(heard.header("apns-push-type"), "alert");
        assert_eq!(heard.header("apns-priority"), "10");
        let expires: u64 = heard.header("apns-expiration").parse().unwrap();
        assert!((now() + 500..=now() + 600).contains(&expires));
        let body: Value = serde_json::from_slice(&heard.body).unwrap();
        assert_eq!(body, json!({"aps": {"alert": {"title": "Polaris", "body": text}, "sound": "default"}}), "nothing else goes out");

        let (head, claims) = s.pass(heard);
        assert_eq!(head, json!({"alg": "ES256", "kid": "ABC123DEFG"}));
        assert_eq!(claims["iss"], "DEF123GHIJ");
        assert!(now() - claims["iat"].as_u64().unwrap() < 60);
        passes.push(heard.header("authorization").to_owned());
    }
    assert!(passes.iter().all(|p| *p == passes[0]), "Apple does not like many new provider tokens");

    assert_eq!(s.send(&Notice { sandbox: true, ..notice(What::Done) }).await.unwrap(), Reply::Sent);
    assert_eq!((s.apple.heard().len(), s.sandbox.heard().len()), (0, 1), "an app from Xcode has a server of its own");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_is_not_in_the_config_is_refused() {
    let s = Setup::new("stranger").await;
    let stranger = listen(&Key::generate(), 0).await.unwrap();
    let e = soon(push::send(&stranger, &s.service, &notice(What::Done))).await.unwrap_err();
    assert!(e.to_string().contains("does not know this computer"), "{e:#}");
    assert_eq!(s.apple.heard().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_computer_hears_what_apple_says() {
    let s = Setup::new("answers").await;
    for (says, reply) in [((410, "Unregistered"), Reply::Gone), ((400, "BadDeviceToken"), Reply::Failed), ((500, ""), Reply::Failed), ((200, ""), Reply::Sent)] {
        s.apple.say(&[says]);
        assert_eq!(s.send(&notice(What::Done)).await.unwrap(), reply, "{says:?}");
        assert_eq!(s.apple.heard().len(), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_provider_token_is_made_anew_once() {
    let s = Setup::new("expired").await;
    let expired = (403, "ExpiredProviderToken");
    s.apple.say(&[expired]);
    assert_eq!(s.send(&notice(What::Done)).await.unwrap(), Reply::Sent);
    let heard = s.apple.heard();
    assert_eq!(heard.len(), 2);
    assert_ne!(heard[0].header("authorization"), heard[1].header("authorization"));
    s.pass(&heard[1]);

    s.apple.say(&[expired, expired]);
    assert_eq!(s.send(&notice(What::Done)).await.unwrap(), Reply::Failed);
    assert_eq!(s.apple.heard().len(), 2, "it does not go on");

    // A wrong key: another token would be as wrong.
    s.apple.say(&[(403, "InvalidProviderToken")]);
    assert_eq!(s.send(&notice(What::Done)).await.unwrap(), Reply::Failed);
    assert_eq!(s.apple.heard().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_can_send_so_many_a_minute() {
    let s = Setup::new("limit").await;
    // Some at the same time: they take turns, and none is lost.
    let done = notice(What::Done);
    let (a, b, c) = tokio::join!(s.send(&done), s.send(&done), s.send(&done));
    assert_eq!([a.unwrap(), b.unwrap(), c.unwrap()], [Reply::Sent; 3]);
    for _ in 3..NOTICES {
        assert_eq!(s.send(&done).await.unwrap(), Reply::Sent);
    }
    assert_eq!(s.send(&done).await.unwrap(), Reply::Failed);
    assert_eq!(s.apple.heard().len(), NOTICES);
    assert_eq!(s.apple.busy.lock().unwrap().1, 1, "one connection of a computer at a time");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_says_nothing_is_cut_off() {
    let s = Setup::new("silent").await;
    let connection = soon(s.computer.connect(s.at.clone(), push::ALPN)).await.unwrap();
    let start = Instant::now();
    soon(connection.closed()).await;
    assert!(start.elapsed() < Duration::from_secs(15), "that was not the service");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notice_that_says_anything_else_is_refused() {
    let s = Setup::new("odd").await;
    let good = json!({"token": "ab".repeat(32), "sandbox": false, "what": "done"});
    let with = |key: &str, value: Value| {
        let mut odd = good.clone();
        odd[key] = value;
        odd
    };
    let odd = [
        with("token", "Fix the login page, it is in src/login.rs, and be quick about it".into()),
        with("token", "../".repeat(22).into()),
        with("token", "ab".into()),
        with("what", "An agent wants money.".into()),
        with("thread", "Fix the login".into()),
        with("token", "ab".repeat(600).into()),
    ];
    for (message, taken) in odd.iter().map(|m| (m, false)).chain([(&good, true)]) {
        let reply = soon(async {
            let connection = s.computer.connect(s.at.clone(), push::ALPN).await?;
            let (mut tx, mut rx) = connection.open_bi().await?;
            wire::write(&mut tx, message).await?;
            wire::read::<Reply>(&mut rx, push::LONGEST).await
        });
        assert_eq!(reply.await.is_ok(), taken, "{message}");
        assert_eq!(s.apple.heard().len(), usize::from(taken), "{message}");
    }
}

#[test]
fn a_wrong_config_is_one_clear_line() {
    let dir = Dir::new("config");
    let (key, _) = key_file(&dir.0);
    let file = dir.0.join("polaris-push.toml");
    let me = public(&Key::generate());
    let good = config(&me, 47812, &key);
    let not_a_key = dir.0.join("not.p8");
    std::fs::write(&not_a_key, "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n").unwrap();
    let wrong = [
        (good.replace("port = 47812", "port = \"high\""), "line 2"),
        (good.replace("port = 47812", "prot = 47812"), "line 2"),
        (good.replace("port = 47812\n", ""), "polaris-push.toml: missing field `port`"),
        (good.replace("port = 47812", "port = 0"), "port is 0"),
        (good.replace(&me, "me"), "\"me\" is not a public key"),
        (good.replace(&format!("\"{me}\""), ""), "computers is empty"),
        (good.replace("DEF123GHIJ", "DEF"), "team_id"),
        (good.replace("ABC123DEFG", "ABC 123 DE"), "key_id"),
        (good.replace("com.example.polaris", "polaris\\r\\nx"), "topic"),
        (config(&me, 47812, &dir.0.join("none.p8")), "none.p8 cannot be read"),
        (config(&me, 47812, &not_a_key), "is not a .p8 key"),
    ];
    for (text, says) in wrong {
        std::fs::write(&file, &text).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_polaris-push")).arg(&file).output().unwrap();
        let said = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{said}");
        assert!(said.contains(says) && said.trim_end().lines().count() == 1, "{says}: {said}");
        println!("{}", said.trim_end());
    }
}

#[test]
fn it_says_who_it_is_and_stays_that() {
    let dir = Dir::new("start");
    let (key, _) = key_file(&dir.0);
    let port = std::net::UdpSocket::bind("0.0.0.0:0").unwrap().local_addr().unwrap().port();
    let (file, state) = (dir.0.join("polaris-push.toml"), dir.0.join("state"));
    std::fs::write(&file, config(&public(&Key::generate()), port, &key)).unwrap();
    let start = || {
        let mut service = Command::new(env!("CARGO_BIN_EXE_polaris-push")).arg(&file).env("STATE_DIRECTORY", &state).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(service.stdout.take().unwrap()).read_line(&mut line).unwrap();
        service.kill().unwrap();
        service.wait().unwrap();
        line
    };
    let first = start();
    let id = public(&Key::in_folder(&state).unwrap());
    assert_eq!(first.trim_end(), format!("public key {id}, UDP port {port}"));
    assert_eq!(start(), first);
}
