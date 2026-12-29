//! `polaris-push <config file>`: see README.md.

use anyhow::{Context, Result};
use polaris_link::book::Key;
use polaris_push::{APPLE, Config, Service, listen};
use std::path::Path;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    let Err(e) = run().await else { return ExitCode::SUCCESS };
    eprintln!("polaris-push: {e:#}");
    ExitCode::FAILURE
}

async fn run() -> Result<()> {
    let file = std::env::args_os().nth(1).context("usage: polaris-push <config file>")?;
    let config = Config::read(Path::new(&file))?;
    let port = config.port;
    let service = Service::new(config, APPLE)?;
    // systemd makes it and says where it is.
    let state = std::env::var_os("STATE_DIRECTORY").context("STATE_DIRECTORY is not set: the folder this service keeps its own key in")?;
    let endpoint = listen(&Key::in_folder(Path::new(&state))?, port).await?;
    println!("public key {}, UDP port {port}", endpoint.id());
    service.run(endpoint).await;
    Ok(())
}
