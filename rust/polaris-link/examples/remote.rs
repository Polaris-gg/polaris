//! Another device, in a terminal: for trying Polaris Link without a phone. `host` is a computer
//! for it to connect to.
//!
//! ```sh
//! cargo run -p polaris-link --example remote -- /tmp/device 'polaris://pair?…'   # once
//! cargo run -p polaris-link --example remote -- /tmp/device                      # from then on
//! ```
//!
//! It keeps its key and the computer's place in that folder. Then type `help`.

use polaris_link::book::Key;
use polaris_link::client::Client;
use polaris_link::ticket::{Place, Ticket};
use polaris_link::wire::{Command, Decision, Message, Overview, Picked, ToDevice, View};
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, BufReader};

const HELP: &str = "list | watch <n> | earlier | send <text> | steer <text> | new <project n> <text> | stop | resume\n\
                    approve | always | decline | cancel | reply <answer> | implement | access <supervised|auto_edits|auto|full>\n\
                    notify <a phone's token, or none> | quit";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(dir) = args.next().map(PathBuf::from) else { anyhow::bail!("usage: remote <folder> [pairing link]") };
    let place = dir.join("host.json");
    let key = Key::in_folder(&dir)?;
    let keep = |p: &Place| anyhow::Ok(std::fs::write(&place, serde_json::to_vec(p)?)?);
    let (mut client, mut news) = match args.next() {
        Some(link) => {
            let ticket: Ticket = link.parse()?;
            Client::pair(&key, "Terminal", &ticket, |n| println!("waiting: allow this device on the computer, if that shows {n} too")).await?
        }
        None => Client::connect(&key, "Terminal", &serde_json::from_slice::<Place>(&std::fs::read(&place)?)?).await?,
    };
    keep(&client.place)?;
    println!("connected to {} ({})", client.host, client.level);

    let (mut overview, mut view, mut thread) = (Overview::default(), View::default(), None::<String>);
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line? else { break };
                let (word, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
                let rest = rest.trim().to_owned();
                let here = thread.clone().unwrap_or_default();
                let ask = view.waits.asks.iter().find(|a| !a.answered);
                let answer = |decision| ask.map(|a| Command::Answer { thread: here.clone(), ask: a.id.clone(), decision });
                let command = match word {
                    "" => continue,
                    "quit" => break,
                    "list" => {
                        overview.projects.iter().enumerate().for_each(|(i, p)| println!("project {i}: {}", p.name));
                        overview.threads.iter().enumerate().for_each(|(i, t)| println!("thread {i}: {} [{:?}, {}, {}]", t.title, t.status, t.agent, t.access));
                        continue;
                    }
                    "watch" => match rest.parse::<usize>().ok().and_then(|i| overview.threads.get(i)) {
                        Some(t) => {
                            thread = Some(t.id.clone());
                            view = View::default();
                            Some(Command::Watch { thread: thread.clone() })
                        }
                        None => None,
                    },
                    "earlier" => Some(Command::Earlier),
                    "send" | "steer" => Some(Command::Send { thread: here, text: rest, steer: word == "steer" }),
                    "new" => rest.split_once(' ').and_then(|(i, text)| Some(Command::NewThread { project: overview.projects.get(i.parse::<usize>().ok()?)?.id.clone(), text: text.into() })),
                    "stop" => Some(Command::Stop { thread: here }),
                    "resume" => Some(Command::Resume { thread: here }),
                    "approve" => answer(Decision::Approve),
                    "always" => answer(Decision::ApproveForSession),
                    "decline" => answer(Decision::Decline),
                    "cancel" => answer(Decision::Cancel),
                    // The same answer to each question: enough to try it.
                    "reply" => ask.map(|a| Command::Questions { thread: here, ask: a.id.clone(), answers: a.questions.iter().map(|q| Picked { question: q.question.clone(), answers: vec![rest.clone()] }).collect() }),
                    "implement" => view.messages.iter().rev().find_map(|m| match m {
                        Message::Plan { id, waits: true, .. } => Some(Command::Implement { thread: here.clone(), plan: id.clone() }),
                        _ => None,
                    }),
                    "access" => Some(Command::Access { thread: here, access: rest }),
                    "notify" => Some(Command::Notify { token: Some(rest).filter(|t| !t.is_empty()), sandbox: true }),
                    _ => {
                        println!("{HELP}");
                        continue;
                    }
                };
                match command {
                    Some(c) => { client.ask(c).await?; }
                    None => println!("nothing to do that with"),
                }
            }
            message = news.recv() => match message {
                None => { println!("the computer closed the connection"); break }
                Some(ToDevice::Overview(o)) => overview.apply(o),
                Some(ToDevice::Place { at, relay }) => {
                    (client.place.at, client.place.relay) = (at, relay);
                    keep(&client.place)?;
                }
                Some(ToDevice::Earlier { thread, start, messages }) => {
                    messages.iter().for_each(|m| println!("  {m:?}"));
                    view.apply_earlier(&thread, start, messages)?;
                    println!("  that is from message {start} on");
                }
                Some(ToDevice::Thread(u)) => {
                    println!("  update: {} new messages, {} new bytes of text", u.messages.len(), u.append.len());
                    let known = view.end();
                    view.apply(*u)?;
                    println!("[{:?}, {}] {}, {} queued", view.info.status, view.info.access, view.info.title, view.waits.queued.len());
                    view.messages.iter().skip(known.saturating_sub(view.start + 1)).for_each(|m| println!("  {m:?}"));
                    for a in view.waits.asks.iter().filter(|a| !a.answered) {
                        println!("  ASKS: {}: {}{}", a.title, a.detail, if a.cut { " (this is not all of it: look at the computer)" } else { "" });
                        a.questions.iter().for_each(|q| println!("    {} {:?}", q.question, q.options.iter().map(|o| &o.label).collect::<Vec<_>>()));
                    }
                }
                Some(ToDevice::Reply { id, error, thread: made }) => {
                    println!("reply {id}: {}", error.unwrap_or_else(|| "ok".into()));
                    if made.is_some() {
                        thread = made;
                        view = View::default();
                        client.ask(Command::Watch { thread: thread.clone() }).await?;
                    }
                }
                Some(other) => println!("{other:?}"),
            },
        }
    }
    client.close().await;
    // A line that is still waited for would keep the program from ending.
    std::process::exit(0)
}
