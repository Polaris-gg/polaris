//! A computer with stand-in agents, in a terminal: something for `remote` to connect to. No real
//! agent runs.
//!
//! ```sh
//! cargo run -p polaris-link --example host -- /tmp/computer
//! ```
//!
//! It keeps its key and devices in that folder. Then type `help`. With a relay (`relay/`), name its
//! address after the folder, and its token in `RELAY_TOKEN`.

#[path = "../tests/stand_in/mod.rs"]
mod stand_in;

use polaris_link::book::Book;
use polaris_link::host::{Host, HostEvent, PairAsk};
use polaris_link::relay::Relay;
use polaris_link::wire::Level;
use stand_in::App;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};

const HELP: &str = "pair | allow <view|reply|full> | decline | devices | level <n> <view|reply|full> | remove <n> | relay | quit";

fn level(word: &str) -> Option<Level> {
    match word {
        "view" => Some(Level::View),
        "reply" => Some(Level::Reply),
        "full" => Some(Level::Full),
        _ => None,
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let Some(dir) = std::env::args().nth(1) else { anyhow::bail!("usage: host <folder> [relay]") };
    let relay = std::env::args().nth(2).map(|url| Relay::new(&url, &std::env::var("RELAY_TOKEN").unwrap_or_default())).transpose()?;
    Book::open(Path::new(&dir))?.set_relay(relay)?;
    let (host, mut events) = Host::start(Path::new(&dir), "Example computer").await?;
    println!("listening at {:?}", host.place().at);
    if let Some(port) = host.port_taken() {
        println!("Another program has port {port}: devices paired before do not find this computer.");
    }
    let mut app = App::new();
    let mut asks: Vec<PairAsk> = vec![];
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut tick = tokio::time::interval(Duration::from_millis(150));
    loop {
        tokio::select! {
            _ = tick.tick() => if !app.work() { continue },
            event = events.recv() => match event.and_then(|e| app.take(e)) {
                Some(HostEvent::PairAsk(ask)) => {
                    println!("\"{}\" wants to connect. It has to show {}. Then: allow <level>, or decline", ask.name, ask.number);
                    asks.push(ask);
                }
                Some(HostEvent::PairGone(key)) => asks.retain(|a| a.key != key),
                Some(HostEvent::Devices) => println!("connected now: {}", host.online().len()),
                Some(HostEvent::Trouble(why)) => println!("{why}"),
                Some(HostEvent::Relay) => println!("the relay: {:?}", host.relayed()),
                _ => {}
            },
            line = lines.next_line() => {
                let Some(line) = line? else { break };
                let words: Vec<&str> = line.split_whitespace().collect();
                let device = |n: &str| host.devices().get(n.parse::<usize>().ok()?).map(|d| d.id.clone());
                match words[..] {
                    [] => {}
                    ["quit"] => break,
                    ["pair"] => println!("{}", host.pair()),
                    ["relay"] => println!("{:?}: {:?}", host.place().relay, host.relayed()),
                    ["allow", l] if level(l).is_some() && !asks.is_empty() => host.decide(asks.remove(0).key, level(l)),
                    ["decline"] if !asks.is_empty() => host.decide(asks.remove(0).key, None),
                    ["devices"] => host.devices().iter().enumerate().for_each(|(i, d)| println!("{i}: {} ({}){}", d.name, d.level, if host.online().contains(&d.id) { ", connected" } else { "" })),
                    ["level", n, l] => match (device(n), level(l)) {
                        (Some(id), Some(l)) => host.set_level(&id, l)?,
                        _ => println!("{HELP}"),
                    },
                    ["remove", n] => match device(n) {
                        Some(id) => host.remove(&id)?,
                        None => println!("{HELP}"),
                    },
                    _ => println!("{HELP}"),
                }
            }
        }
        app.show(&host);
    }
    host.stop();
    // The devices are told.
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(())
}
