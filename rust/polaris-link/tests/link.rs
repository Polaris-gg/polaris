//! A host and devices, over real connections on this computer. The app and its agents are a
//! stand-in.

mod stand_in;

use polaris_link::book::Key;
use polaris_link::client::Client;
use polaris_link::host::{Host, HostEvent, PairAsk};
use polaris_link::ticket::Ticket;
use polaris_link::wire::*;
use stand_in::App;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{Receiver, UnboundedReceiver, unbounded_channel};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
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

/// A computer with a stand-in for Polaris.
struct Computer {
    host: Arc<Host>,
    app: Arc<Mutex<App>>,
    asks: UnboundedReceiver<PairAsk>,
    /// The agents write a word at each look while this is so.
    writing: Arc<Mutex<bool>>,
    _dir: Dir,
}

impl Computer {
    async fn new(name: &str) -> Computer {
        let dir = Dir::new(name);
        let (host, mut events) = Host::start(&dir.0, "Mac mini").await.unwrap();
        let (host, app, writing) = (Arc::new(host), Arc::new(Mutex::new(App::new())), Arc::new(Mutex::new(true)));
        let (ask, asks) = unbounded_channel();
        tokio::spawn({
            let (host, app, writing) = (Arc::downgrade(&host), app.clone(), writing.clone());
            async move {
                loop {
                    let event = tokio::time::timeout(Duration::from_millis(20), events.recv()).await;
                    let Some(host) = host.upgrade() else { break };
                    let mut app = app.lock().unwrap();
                    match event {
                        Ok(None) => break,
                        Ok(Some(e)) => {
                            if let Some(HostEvent::PairAsk(a)) = app.take(e) {
                                let _ = ask.send(a);
                            }
                        }
                        Err(_) if *writing.lock().unwrap() => drop(app.work()),
                        Err(_) => {}
                    }
                    app.show(&host);
                }
            }
        });
        Computer { host, app, asks, writing, _dir: dir }
    }

    async fn asked(&mut self) -> PairAsk {
        soon(self.asks.recv()).await.unwrap()
    }

    /// Pairs a new device.
    async fn pair(&mut self, level: Level) -> (Key, Client, Receiver<ToDevice>) {
        let (key, ticket, host) = (Key::generate(), self.host.pair(), self.host.clone());
        let device = Client::pair(&key, "Phone", &ticket, |_| {});
        let allow = async { host.decide(self.asked().await.key, Some(level)) };
        let (paired, ()) = soon(async { tokio::join!(device, allow) }).await;
        let (client, news) = paired.unwrap();
        (key, client, news)
    }

    async fn connect(&self, key: &Key) -> anyhow::Result<(Client, Receiver<ToDevice>)> {
        soon(Client::connect(key, "Phone", &self.host.place())).await
    }
}

async fn soon<T>(f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), f).await.expect("took too long")
}

/// The next message that `pick` takes.
async fn heard<T>(news: &mut Receiver<ToDevice>, mut pick: impl FnMut(ToDevice) -> Option<T>) -> T {
    soon(async {
        loop {
            if let Some(t) = pick(news.recv().await.expect("the connection ended")) {
                return t;
            }
        }
    })
    .await
}

/// Asks for something and waits for the outcome: the thread that was made, or why not.
async fn ask(client: &mut Client, news: &mut Receiver<ToDevice>, command: Command) -> Result<Option<String>, String> {
    let n = client.ask(command).await.unwrap();
    heard(news, |m| match m {
        ToDevice::Reply { id, error, thread } if id == n => Some(error.map_or(Ok(thread), Err)),
        _ => None,
    })
    .await
}

/// Watches a thread until it is as `until` says.
async fn see(news: &mut Receiver<ToDevice>, view: &mut View, until: impl Fn(&View) -> bool) {
    heard(news, |m| {
        if let ToDevice::Thread(u) = m {
            view.apply(*u).unwrap();
        }
        until(view).then_some(())
    })
    .await;
}

fn why(r: anyhow::Result<(Client, Receiver<ToDevice>)>) -> String {
    r.err().expect("it was let in").to_string()
}

fn watch(thread: &str) -> Command {
    Command::Watch { thread: Some(thread.into()) }
}

fn send(text: &str) -> Command {
    Command::Send { thread: "t0".into(), text: text.into(), steer: false }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_devices_that_were_allowed_come_in() {
    let mut mac = Computer::new("admit").await;
    let host = mac.host.clone();
    let thief = Key::generate();

    // Neither without a code, nor with a wrong one.
    assert!(why(mac.connect(&thief).await).contains("not paired"));
    let right = host.pair();
    let wrong = Ticket { code: "0".repeat(32), ..right.clone() };
    assert!(why(soon(Client::pair(&thief, "x", &wrong, |_| {})).await).contains("used already or is too old"));
    assert!(host.pairing(), "a wrong code does not use up the right one");

    // Not with the right one either, if it is declined.
    let no = async { host.decide(mac.asked().await.key, None) };
    let (r, ()) = soon(async { tokio::join!(Client::pair(&thief, "x", &right, |_| {}), no) }).await;
    assert!(why(r).contains("declined"));
    assert!(host.devices().is_empty() && !host.pairing());

    // A new link takes the place of the last one.
    let old = host.pair();
    host.pair();
    assert!(why(soon(Client::pair(&thief, "x", &old, |_| {})).await).contains("used already"));
    // One that was taken back works no more.
    let ended = host.pair();
    host.end_pairing();
    assert!(why(soon(Client::pair(&thief, "x", &ended, |_| {})).await).contains("used already"));
    assert!(host.devices().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_works_once_and_a_removed_device_stays_out() {
    let mut mac = Computer::new("once").await;
    let (host, key, ticket) = (mac.host.clone(), Key::generate(), mac.host.pair());
    let mut shown = String::new();
    let allow = async {
        let ask = mac.asked().await;
        assert_eq!(ask.name, "Phone");
        // Meanwhile somebody else tries the same link: they are not even asked about.
        assert!(why(soon(Client::pair(&Key::generate(), "Phone", &ticket, |_| panic!("it got a number"))).await).contains("used already"));
        host.decide(ask.key, Some(Level::Reply));
        ask.number
    };
    let (paired, number) = soon(async { tokio::join!(Client::pair(&key, "Phone", &ticket, |n| shown = n.to_owned()), allow) }).await;
    let (client, _news) = paired.unwrap();
    assert_eq!(shown, number, "both sides show the same");
    assert!(number.len() == 6 && number.bytes().all(|b| b.is_ascii_digit()), "{number}");
    assert_eq!((client.host.as_str(), client.level, &client.place), ("Mac mini", Level::Reply, &host.place()));
    assert_eq!(host.online().len(), 1);
    client.close().await;

    assert!(why(soon(Client::pair(&Key::generate(), "x", &ticket, |_| {})).await).contains("used already"));
    let (client, mut news) = mac.connect(&key).await.unwrap();

    // Removed, it is cut off and stays out.
    host.remove(&host.devices()[0].id).unwrap();
    soon(async { while news.recv().await.is_some() {} }).await;
    drop(client);
    assert!(why(mac.connect(&key).await).contains("not paired"));
}

#[tokio::test(flavor = "multi_thread")]
async fn each_pairing_has_a_number_of_its_own() {
    let mut mac = Computer::new("number").await;
    let (host, key) = (mac.host.clone(), Key::generate());
    let mut numbers = std::collections::HashSet::new();
    for _ in 0..4 {
        let ticket = host.pair();
        let no = async {
            let ask = mac.asked().await;
            host.decide(ask.key, None);
            ask.number
        };
        let (_, number) = soon(async { tokio::join!(Client::pair(&key, "x", &ticket, |_| {}), no) }).await;
        numbers.insert(number);
    }
    // The same two keys each time. Four of a million alike do not happen by chance.
    assert!(numbers.len() > 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_does_what_its_level_allows() {
    let mut mac = Computer::new("level").await;
    let (_, mut client, mut news) = mac.pair(Level::View).await;
    let id = mac.host.devices()[0].id.clone();
    let t = || "t0".to_owned();
    let of_reply = || {
        [
            send("hello"),
            Command::NewThread { project: "p".into(), text: "new".into() },
            Command::Stop { thread: t() },
            Command::Resume { thread: t() },
            Command::Answer { thread: t(), ask: "a".into(), decision: Decision::Approve },
            Command::Questions { thread: t(), ask: "a".into(), answers: vec![] },
        ]
    };
    let access = || Command::Access { thread: t(), access: "full".into() };
    for (level, reply, full) in [(Level::View, false, false), (Level::Reply, true, false), (Level::Full, true, true), (Level::View, false, false)] {
        if client.level != level {
            mac.host.set_level(&id, level).unwrap();
            client.level = heard(&mut news, |m| if let ToDevice::Level { level } = m { Some(level) } else { None }).await;
        }
        assert_eq!(client.level, level);
        mac.app.lock().unwrap().did.clear();
        assert_eq!(ask(&mut client, &mut news, watch("t0")).await, Ok(None), "all may read");
        let mut allowed = vec![];
        for (command, may) in of_reply().into_iter().map(|c| (c, reply)).chain([(access(), full)]) {
            let refused = ask(&mut client, &mut news, command.clone()).await.err().is_some_and(|e| e.contains("may not do that"));
            assert_eq!(refused, !may, "{level}: {command:?}");
            allowed.extend(may.then_some(command));
        }
        assert_eq!(mac.app.lock().unwrap().did, allowed, "nothing else reached the app");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_goes_on_after_a_new_connection_and_nothing_is_sent_twice() {
    let mut mac = Computer::new("again").await;
    let (key, mut client, mut news) = mac.pair(Level::Reply).await;
    let mut view = View::default();
    client.ask(watch("t0")).await.unwrap();
    client.ask(send("hello")).await.unwrap();
    let words = |v: &View| match v.messages.last() {
        Some(Message::Assistant { text }) => text.split(' ').count(),
        _ => 0,
    };
    see(&mut news, &mut view, |v| words(v) > 3).await;
    // The connection goes in the middle of it, and the agent writes on.
    drop((client, news));
    let half = words(&view);

    let (mut client, mut news) = mac.connect(&key).await.unwrap();
    client.ask(watch("t0")).await.unwrap();
    let mut again = View::default();
    see(&mut news, &mut again, |v| v.info.status == Status::Done).await;
    assert!(words(&again) > half);
    assert_eq!(again.messages, mac.app.lock().unwrap().threads[0].messages, "it is all there, once");
    assert_eq!(mac.app.lock().unwrap().did, [send("hello")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approval_is_answered_once() {
    let mut mac = Computer::new("twice").await;
    let (_, mut phone, mut on_phone) = mac.pair(Level::Reply).await;
    let (_, mut tablet, mut on_tablet) = mac.pair(Level::Reply).await;
    let (mut a, mut b) = (View::default(), View::default());
    phone.ask(watch("t0")).await.unwrap();
    tablet.ask(watch("t0")).await.unwrap();
    phone.ask(send("please approve")).await.unwrap();
    see(&mut on_phone, &mut a, |v| !v.waits.asks.is_empty()).await;
    see(&mut on_tablet, &mut b, |v| !v.waits.asks.is_empty()).await;
    assert_eq!(a.waits.asks, b.waits.asks);
    let answer = |decision| Command::Answer { thread: "t0".into(), ask: a.waits.asks[0].id.clone(), decision };
    let (one, two) = tokio::join!(ask(&mut phone, &mut on_phone, answer(Decision::Approve)), ask(&mut tablet, &mut on_tablet, answer(Decision::Decline)));
    assert!(one.is_ok() != two.is_ok(), "{one:?} {two:?}");
    assert!(one.and(two).unwrap_err().contains("answered already"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_is_carried_out_once() {
    let mut mac = Computer::new("plan").await;
    let (_, mut phone, mut news) = mac.pair(Level::Reply).await;
    let mut view = View::default();
    phone.ask(watch("t0")).await.unwrap();
    phone.ask(send("make a plan")).await.unwrap();
    see(&mut news, &mut view, |v| v.info.status == Status::Plan).await;
    let Some(Message::Plan { id, waits: true, .. }) = view.messages.last().cloned() else { panic!("{:?}", view.messages) };
    let go = Command::Implement { thread: "t0".into(), plan: id };
    assert_eq!(ask(&mut phone, &mut news, go.clone()).await, Ok(None));
    assert!(ask(&mut phone, &mut news, go).await.unwrap_err().contains("not wait any more"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_thread_is_read_back_to_its_start() {
    let mut mac = Computer::new("long").await;
    let messages: Vec<_> = (0..350).map(|i| Message::Tool { id: i.to_string(), name: "Bash".into(), summary: format!("step {i}"), output: Some("\u{1b}".repeat(2500)), is_error: false }).collect();
    mac.app.lock().unwrap().threads[0].messages = messages.clone();
    let (_, mut client, mut news) = mac.pair(Level::View).await;
    assert!(ask(&mut client, &mut news, Command::Earlier).await.is_err(), "of no thread");
    client.ask(watch("t0")).await.unwrap();
    let mut view = View::default();
    see(&mut news, &mut view, |v| !v.messages.is_empty()).await;
    assert!(view.start > 300, "it starts with the last page");
    while view.start > 0 {
        client.ask(Command::Earlier).await.unwrap();
        let before = view.start;
        heard(&mut news, |m| if let ToDevice::Earlier { thread, start, messages } = m { Some(view.apply_earlier(&thread, start, messages)) } else { None }).await.unwrap();
        assert!(view.start < before);
    }
    assert_eq!(view.messages, messages);

    // A change to what was read back arrives too, where the host still has it on show.
    mac.app.lock().unwrap().threads[0].messages.push(Message::Worked { secs: 9, stopped: false });
    see(&mut news, &mut view, |v| v.messages.last() == Some(&Message::Worked { secs: 9, stopped: false })).await;
    assert_eq!((view.start, view.messages.len()), (0, 351));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_too_long_is_cut_and_does_not_end_the_connection() {
    let mut mac = Computer::new("cut").await;
    // Each is longer than a message may be, and the title too.
    let long = "\u{1b}".repeat(LONGEST / 5);
    {
        let mut app = mac.app.lock().unwrap();
        app.threads[0].info.title = long.clone();
        app.threads[0].messages = (0..40).map(|i| Message::Tool { id: i.to_string(), name: "Bash".into(), summary: String::new(), output: Some(long.clone()), is_error: false }).collect();
    }
    let short = |m: &Message| matches!(m, Message::Tool { output: Some(o), .. } if o.len() < 10_000 && o.ends_with('\u{2026}'));
    let (_, mut client, mut news) = mac.pair(Level::View).await;
    let overview = heard(&mut news, |m| if let ToDevice::Overview(o) = m { Some(o) } else { None }).await;
    assert!(overview.threads[0].title.len() < 1000 && overview.threads[0].title.ends_with('\u{2026}'));

    client.ask(watch("t0")).await.unwrap();
    let mut view = View::default();
    see(&mut news, &mut view, |v| !v.messages.is_empty()).await;
    assert!(view.start > 0 && view.messages.iter().all(short));

    client.ask(Command::Earlier).await.unwrap();
    let earlier = heard(&mut news, |m| if let ToDevice::Earlier { messages, .. } = m { Some(messages) } else { None }).await;
    assert!(earlier.len() > 1 && earlier.iter().all(short));
    assert_eq!(ask(&mut client, &mut news, watch("t0")).await, Ok(None), "it is still connected");
}

#[tokio::test(flavor = "multi_thread")]
async fn updates_go_out_together() {
    let mut mac = Computer::new("pace").await;
    *mac.writing.lock().unwrap() = false;
    let (_, mut client, mut news) = mac.pair(Level::View).await;
    ask(&mut client, &mut news, watch("t0")).await.unwrap();
    let mut view = View::default();
    see(&mut news, &mut view, |v| v.info.id == "t0").await;
    let at = tokio::time::Instant::now();
    for n in 1..=500 {
        let info = view.info.clone();
        mac.host.show_thread("t0", Some(View { info, messages: vec![Message::Worked { secs: n, stopped: false }], ..View::default() }));
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let mut came = 0;
    // The stand-in shows its own, empty thread in between: what matters is how many go out.
    let _ = tokio::time::timeout(Duration::from_millis(300), async {
        while let Some(m) = news.recv().await {
            came += usize::from(matches!(m, ToDevice::Thread(_)));
        }
    })
    .await;
    let most = at.elapsed().as_millis() as usize / 100 + 2;
    assert!(came > 1 && came <= most, "{came} of 500, at most {most}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_that_is_gone_is_told_once() {
    let mut mac = Computer::new("gone").await;
    let (_, mut client, mut news) = mac.pair(Level::View).await;
    let gone = |m| if let ToDevice::Gone { thread } = m { Some(thread) } else { None };
    client.ask(watch("nowhere")).await.unwrap();
    assert_eq!(heard(&mut news, gone).await, "nowhere");
    client.ask(watch("t0")).await.unwrap();
    let mut view = View::default();
    see(&mut news, &mut view, |v| v.info.title == "First thread").await;
    mac.app.lock().unwrap().threads.clear();
    let mut overview = Overview { threads: vec![view.info.clone()], ..Overview::default() };
    let mut told = 0;
    let _ = tokio::time::timeout(Duration::from_millis(600), async {
        while let Some(m) = news.recv().await {
            match m {
                ToDevice::Gone { .. } => told += 1,
                ToDevice::Overview(n) => overview.apply(n),
                _ => {}
            }
        }
    })
    .await;
    assert_eq!((told, overview.threads.len()), (1, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_stops_ends_its_connections_and_comes_back_the_same() {
    let dir = Dir::new("back");
    let (host, mut events) = Host::start(&dir.0, "Mac mini").await.unwrap();
    let (key, ticket) = (Key::generate(), host.pair());
    let allow = async {
        while let Some(e) = events.recv().await {
            if let HostEvent::PairAsk(a) = e {
                return host.decide(a.key, Some(Level::Full));
            }
        }
    };
    let (paired, ()) = soon(async { tokio::join!(Client::pair(&key, "Phone", &ticket, |_| {}), allow) }).await;
    let (_client, mut news) = paired.unwrap();
    let id = host.place().id;
    host.stop();
    soon(async { while news.recv().await.is_some() {} }).await;
    let again = tokio::time::timeout(Duration::from_secs(2), Client::connect(&key, "Phone", &host.place())).await;
    assert!(!again.is_ok_and(|r| r.is_ok()), "nobody listens");
    drop((host, events));

    #[cfg(unix)]
    for (name, mode) in [("", 0o700), ("key", 0o600), ("devices.json", 0o600)] {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(dir.0.join(name)).unwrap().permissions().mode() & 0o777, mode, "{name}");
    }
    let (host, _events) = Host::start(&dir.0, "Mac mini").await.unwrap();
    assert_eq!(host.place().id, id);
    let (client, _) = soon(Client::connect(&key, "Phone", &host.place())).await.unwrap();
    assert_eq!(client.level, Level::Full);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_port_that_is_taken_is_reported() {
    let dir = Dir::new("port");
    // Some other program's port, written down as this computer's.
    let other = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let port = other.local_addr().unwrap().port();
    std::fs::create_dir_all(&dir.0).unwrap();
    std::fs::write(dir.0.join("devices.json"), format!(r#"{{"port":{port}}}"#)).unwrap();
    let (host, _events) = Host::start(&dir.0, "Mac mini").await.unwrap();
    assert_eq!(host.port_taken(), Some(port));
    assert!(host.place().at.iter().all(|a| a.port() != port));
    drop(host);

    // One that lets go of it in a moment, as the app does that an update replaces, is waited for.
    let gone = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(600));
        drop(other);
    });
    let (host, _events) = Host::start(&dir.0, "Mac mini").await.unwrap();
    gone.join().unwrap();
    assert_eq!(host.port_taken(), None);
    assert!(host.place().at.iter().all(|a| a.port() == port));

    // So is this host itself, turned off and on again.
    drop(host);
    let (host, _events) = Host::start(&dir.0, "Mac mini").await.unwrap();
    assert_eq!(host.port_taken(), None);
}
