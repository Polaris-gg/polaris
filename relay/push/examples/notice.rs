//! Says to a service that an agent is done, as a computer would: something to check it with.
//!
//! ```sh
//! cargo run --example notice -- /tmp/computer '<public key>' relay.example.com:47812
//! ```
//!
//! It keeps a key of its own in that folder, which the service's config has to name. The notice is
//! for a phone that does not exist, unless a phone's token follows (and `sandbox`, if Xcode put the
//! app there).

use anyhow::{Context, Result};
use iroh::EndpointAddr;
use polaris_link::book::Key;
use polaris_link::push::{self, Notice, What};
use polaris_push::listen;
use std::path::Path;

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, id, at, phone @ ..] = &args[..] else { anyhow::bail!("usage: notice <folder> <public key> <host:port> [<token> [sandbox]]") };
    let computer = listen(&Key::in_folder(Path::new(folder))?, 0).await?;
    println!("this computer's public key: {}", computer.id());
    let found = tokio::net::lookup_host(at).await.context("the service's address")?;
    let service = found.fold(EndpointAddr::new(id.parse()?), |a, ip| a.with_ip_addr(ip));
    let token = phone.first().cloned().unwrap_or_else(|| "00".repeat(32)).try_into()?;
    let notice = Notice { token, sandbox: phone.get(1).is_some_and(|s| s == "sandbox"), what: What::Done };
    println!("{:?}", push::send(&computer, service, &notice).await?);
    Ok(())
}
