//! A relay of the user's own, for devices that cannot reach the computer directly. How to set one
//! up is in the repository's `relay/`.
//!
//! It hands on packets that it cannot read. What it learns is who talks to whom, from where, when
//! and how much.

use anyhow::{Context, Result, ensure};
use iroh::{RelayConfig, RelayUrl};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relay {
    /// Such as `https://relay.example.com/`.
    pub url: String,
    /// The relay serves whoever has this, and nobody else.
    pub token: String,
}

impl std::fmt::Debug for Relay {
    /// Without the token, which has no place in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Relay").field("url", &self.url).finish_non_exhaustive()
    }
}

impl Relay {
    /// What the user typed, or why it cannot be a relay.
    pub fn new(url: &str, token: &str) -> Result<Relay> {
        let relay = Relay { url: url.trim().into(), token: token.trim().into() };
        let url = relay.config()?.url.to_string();
        Ok(Relay { url, ..relay })
    }

    /// The errors do not repeat what was typed: it may be the token, in the wrong field.
    pub(crate) fn config(&self) -> Result<RelayConfig> {
        const NAME: &str = "The relay's address has to be a name alone, such as https://relay.example.com.";
        // Before `iroh` sees it, which may log what is odd about an address.
        ensure!(!self.url.contains(['?', '#', '@']), NAME);
        let url: RelayUrl = self.url.parse().ok().context(NAME)?;
        let host = url.host_str().unwrap_or_default();
        let here = host == "localhost" || host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
        // Anybody on the way could read the token otherwise.
        ensure!(url.scheme() == "https" || (url.scheme() == "http" && here), "The relay's address has to start with https://.");
        ensure!(!host.is_empty() && url.path() == "/", NAME);
        // What a header takes as a token (RFC 6750). None of it has a meaning in a pairing link.
        let fits = |c: char| c.is_ascii_alphanumeric() || "-._~+/=".contains(c);
        ensure!(!self.token.is_empty(), "The relay's token is missing.");
        ensure!(self.token.chars().all(fits), "The relay's token has to be of letters, digits and - . _ ~ + / = only.");
        let mut config = RelayConfig::from(url);
        if config.url.scheme() == "http" {
            // It tells devices their address on the internet over TLS only.
            config.quic = None;
        }
        Ok(config.with_auth_token(&self.token))
    }
}

/// How this computer stands with its relay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relayed {
    /// Devices can come in through it.
    Connected,
    /// It does not take the token.
    Refused,
    /// It does not answer, or not yet. It is tried again by itself.
    Away,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_has_a_safe_address_and_a_token() {
        let relay = Relay::new(" https://Relay.example.com\n", " t0k-en= ").unwrap();
        assert_eq!((relay.url.as_str(), relay.token.as_str()), ("https://relay.example.com/", "t0k-en="));
        assert!(Relay::new("https://relay.example.com:8443", "t").is_ok());
        assert!(Relay::new("http://127.0.0.1:3340", "t").is_ok() && Relay::new("http://[::1]:3340", "t").is_ok(), "to try it on one computer");
        let secret = "s3cret";
        for (url, token) in [
            ("", secret),
            ("relay.example.com", secret),
            (secret, secret),
            ("http://relay.example.com", secret),
            ("ftp://127.0.0.1", secret),
            ("https://relay.example.com/s3cret", secret),
            ("https://relay.example.com/?token=s3cret", secret),
            ("https://s3cret@relay.example.com", secret),
            ("https://relay.example.com", ""),
            ("https://relay.example.com", "s3cret&more"),
            ("https://relay.example.com", "s3cret\r\nmore"),
        ] {
            let why = format!("{:?}", Relay::new(url, token).expect_err(url));
            assert!(!why.contains(secret), "{why}");
        }
    }

    #[test]
    fn a_token_does_not_get_into_a_log() {
        let relay = Relay::new("https://relay.example.com", "s3cret").unwrap();
        assert_eq!(format!("{relay:?}"), r#"Relay { url: "https://relay.example.com/", .. }"#);
    }
}
