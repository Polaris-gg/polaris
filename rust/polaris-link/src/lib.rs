//! Polaris Link: other devices of yours see and steer the agents on this computer.
//!
//! - [`wire`]: what the two sides say to each other.
//! - [`host`]: the computer the agents run on. It lets in only devices it was paired with.
//! - [`client`]: the other device.
//! - [`line`]: the same for an app with a screen: a connection that is kept up.
//! - `phone` (a feature): [`line`] for apps in other languages.
//! - [`book`]: the paired devices, and this computer's own key.
//! - [`ticket`]: the link in the QR code that starts a pairing.
//!
//! Each side is known by its public key, and connections are encrypted from end to end. Nothing
//! here knows Polaris's own types, so that a phone app can use it without the rest of Polaris.

pub mod book;
pub mod client;
pub mod host;
pub mod line;
#[cfg(feature = "phone")]
pub mod phone;
pub mod push;
pub mod ticket;
pub mod wire;

use anyhow::{Context, Result};
use iroh::endpoint::{BindOpts, Connection, Endpoint, PortmapperConfig, presets};
use iroh::{RelayMode, SecretKey};

#[cfg(feature = "phone")]
uniffi::setup_scaffolding!();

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

/// What the two sides of a connection agree on alone: nobody else can work it out.
fn secret<const N: usize>(connection: &Connection, label: &[u8], about: &[u8]) -> Result<[u8; N]> {
    let mut bytes = [0; N];
    connection.export_keying_material(&mut bytes, label, about).ok().context("the connection has no secrets to compare")?;
    Ok(bytes)
}

/// A number nobody can guess.
fn nonce() -> [u8; 32] {
    // A fresh key's bytes are random ones from the system.
    SecretKey::generate().to_bytes()
}

/// What a host says of its nonce before it hears the device's. The nonce cannot be told from it,
/// and no other nonce has the same.
fn seal(connection: &Connection, nonce: &[u8; 32]) -> Result<[u8; 32]> {
    secret(connection, b"polaris link pairing seal", nonce)
}

/// The six digits both sides show while a device waits to be allowed. Each works them out by
/// itself, from the secrets of this one connection and a nonce of each side.
///
/// Somebody who stands in between, with a connection to each, has two numbers that have to be
/// alike. They could try connections until they are, were it not for the nonces: the host is
/// bound to its own ([`seal`]) before it hears the device's, and the device gives its own before
/// it sees the host's. So whoever is in between has to settle before they know a number, and has
/// one try in a million.
fn number(connection: &Connection, host: &[u8; 32], device: &[u8; 32]) -> Result<String> {
    let bytes = secret(connection, b"polaris link pairing number", &[*host, *device].concat())?;
    Ok(format!("{:06}", u64::from_be_bytes(bytes) % 1_000_000))
}
