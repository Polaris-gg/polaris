//! Polaris Link: other devices of yours see and steer the agents on this computer.
//!
//! - [`wire`]: what the two sides say to each other.
//! - [`host`]: the computer the agents run on. It lets in only devices it was paired with.
//! - [`client`]: the other device.
//! - [`book`]: the paired devices, and this computer's own key.
//! - [`ticket`]: the link in the QR code that starts a pairing.
//!
//! Each side is known by its public key, and connections are encrypted from end to end. Nothing
//! here knows Polaris's own types, so that a phone app can use it without the rest of Polaris.

pub mod book;
pub mod client;
pub mod host;
pub mod ticket;
pub mod wire;

use anyhow::{Context, Result};
use iroh::endpoint::{BindOpts, Connection, Endpoint, PortmapperConfig, presets};
use iroh::{RelayMode, SecretKey};

/// Names the protocol in the connection's handshake. Another number: the two cannot talk.
const ALPN: &[u8] = b"polaris/link/1";

/// An endpoint that talks to nobody by itself: no relay, no address book on the internet, no
/// opening of ports in the router. `port` 0: any free one. Else it is the same for IPv4 and IPv6,
/// so that one rule in a firewall does for both.
async fn endpoint(key: SecretKey, port: u16, listen: bool) -> Result<Endpoint> {
    let mut b = Endpoint::builder(presets::Minimal)
        .secret_key(key)
        .relay_mode(RelayMode::Disabled)
        .portmapper_config(PortmapperConfig::Disabled)
        .bind_addr((std::net::Ipv4Addr::UNSPECIFIED, port))?
        // Not every computer has it.
        .bind_addr_with_opts((std::net::Ipv6Addr::UNSPECIFIED, port), BindOpts::default().set_is_required(false))?;
    if listen {
        b = b.alpns(vec![ALPN.to_vec()]);
    }
    b.bind().await.context("could not open a network port")
}

/// The six digits both sides show while a device waits to be allowed. Each works them out by
/// itself from the secrets of this one connection, so they only agree when there is nobody in
/// between, and a device that used somebody else's pairing link shows other ones.
fn number(connection: &Connection) -> Result<String> {
    let mut bytes = [0; 8];
    connection.export_keying_material(&mut bytes, b"polaris link pairing number", b"").ok().context("the connection has no secrets to compare")?;
    Ok(format!("{:06}", u64::from_be_bytes(bytes) % 1_000_000))
}
