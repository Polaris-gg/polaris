//! What a computer says to the push service, which has Apple show a notification on a phone.
//!
//! The service (`relay/push` at the top of the repository) runs on a server, so it hears as little
//! as will do: which phone, and which of a few things happened. There is no room for more.

use crate::wire;
use anyhow::{Context, Result, ensure};
use iroh::{EndpointAddr, EndpointId};
use iroh::endpoint::{ConnectionError, Endpoint};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Names the protocol in the connection's handshake. Another number: the two cannot talk.
pub const ALPN: &[u8] = b"polaris-push/1";
/// The longest message either side takes, in bytes.
pub const LONGEST: usize = 512;
/// The service's usual port.
const PORT: u16 = 47812;
/// What the service closes a connection with if its config does not name the computer.
pub const UNKNOWN: u32 = 1;
/// How long a notice may take, with Apple's answer.
const SEND: Duration = Duration::from_secs(25);

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// An agent waits to be allowed something.
    Approval,
    /// An agent asks something.
    Question,
    Done,
    Failed,
    /// Nothing: the user tries whether notifications arrive.
    Test,
}

/// Where the push service is, as the user wrote it down.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    /// Its name and port, such as `relay.example.com:47812`.
    pub at: String,
    /// Its public key.
    pub key: String,
}

impl Service {
    /// What the user typed, or why it cannot be the service.
    pub fn new(at: &str, key: &str) -> Result<Service> {
        const AT: &str = "The push service's address has to be a name and a port, such as relay.example.com:47812.";
        let at = at.trim();
        let (name, port) = at.rsplit_once(':').filter(|_| !at.ends_with(']')).map_or((at, Some(PORT)), |(name, port)| (name, port.parse().ok()));
        let port = port.filter(|p| *p != 0).context(AT)?;
        let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-.".contains(c));
        let ipv6 = name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).is_some_and(|n| n.parse::<std::net::Ipv6Addr>().is_ok());
        ensure!(plain(name) || ipv6, AT);
        let key: EndpointId = key.trim().parse().ok().context("That is not the push service's public key. Its log starts with it.")?;
        Ok(Service { at: format!("{}:{port}", name.to_ascii_lowercase()), key: key.to_string() })
    }

    /// Where that is now: a name may lead elsewhere tomorrow.
    async fn find(&self) -> Result<EndpointAddr> {
        let key: EndpointId = self.key.parse().ok().context("The push service's public key is damaged.")?;
        let found = tokio::net::lookup_host(&self.at).await.ok().context("The push service's address is not known. Is this computer online?")?;
        Ok(found.fold(EndpointAddr::new(key), |to, at| to.with_ip_addr(at)))
    }
}

/// What Apple knows a phone's app by: the bytes the app got from it, in hex. It is not shown in
/// logs, as whoever has it knows which phone is meant.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Token(String);

impl Token {
    /// 32 bytes today. Apple says that they may become more.
    const BYTES: std::ops::RangeInclusive<usize> = 32..=100;

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token")
    }
}

impl TryFrom<String> for Token {
    type Error = anyhow::Error;

    fn try_from(mut hex: String) -> Result<Token> {
        let whole = hex.len().is_multiple_of(2) && Token::BYTES.contains(&(hex.len() / 2));
        ensure!(whole && hex.bytes().all(|b| b.is_ascii_hexdigit()), "That is not a phone's token.");
        hex.make_ascii_lowercase();
        Ok(Token(hex))
    }
}

impl From<Token> for String {
    fn from(token: Token) -> String {
        token.0
    }
}

/// One that says more is not taken.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notice {
    pub token: Token,
    /// The app was put on the phone by Xcode: Apple has a server of its own for those.
    pub sandbox: bool,
    pub what: What,
}

/// What came of a notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// Apple has it.
    Sent,
    /// The token is no longer valid: forget it. The phone may come with a new one.
    Gone,
    /// Not sent, for whatever reason. The service's log has it.
    Failed,
}

/// Has the service send a notice. `endpoint`: this computer's own, as the service goes by its key.
/// An error: the service was not reached, or did not take the notice.
pub async fn send(endpoint: &Endpoint, service: &Service, notice: &Notice) -> Result<Reply> {
    let sending = async {
        let connection = endpoint.connect(service.find().await?, ALPN).await.context("The push service does not answer.")?;
        let reply = async {
            let (mut tx, mut rx) = connection.open_bi().await?;
            wire::write(&mut tx, notice).await?;
            wire::read(&mut rx, LONGEST).await
        };
        let reply = reply.await;
        let unknown = matches!(connection.close_reason(), Some(ConnectionError::ApplicationClosed(c)) if c.error_code == UNKNOWN.into());
        connection.close(0u32.into(), b"bye");
        ensure!(!unknown, "The push service does not know this computer.");
        reply
    };
    tokio::time::timeout(SEND, sending).await.ok().context("The push service does not answer.")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_has_no_room_for_text() {
        let hex = "0aF1".repeat(16);
        let notice = Notice { token: hex.clone().try_into().unwrap(), sandbox: true, what: What::Approval };
        let json = serde_json::to_value(&notice).unwrap();
        assert_eq!(json, serde_json::json!({"token": hex.to_lowercase(), "sandbox": true, "what": "approval"}));
        assert_eq!(serde_json::from_value::<Notice>(json.clone()).unwrap(), notice);
        assert!(!format!("{notice:?}").contains("0af1"), "the token does not get into a log");

        let mut more = json;
        more["thread"] = "Fix the login".into();
        assert!(serde_json::from_value::<Notice>(more).is_err());
    }

    #[test]
    fn the_service_has_a_name_a_port_and_a_key() {
        let key = iroh::SecretKey::from_bytes(&[7; 32]).public().to_string();
        let at = |s: &str| Service::new(s, &format!(" {key}\n")).map(|s| (s.at, s.key == key)).ok();
        for (typed, meant) in [
            (" Relay.example.com:4000 ", "relay.example.com:4000"),
            ("relay.example.com", "relay.example.com:47812"),
            ("203.0.113.7", "203.0.113.7:47812"),
            ("[2001:db8::7]", "[2001:db8::7]:47812"),
            ("[2001:db8::7]:4000", "[2001:db8::7]:4000"),
        ] {
            assert_eq!(at(typed), Some((meant.to_owned(), true)), "{typed}");
        }
        for wrong in ["", ":47812", "relay.example.com:", "relay.example.com:0", "relay.example.com:70000", "https://relay.example.com", "relay.example.com/x", "2001:db8::7", "[relay]", "a b"] {
            assert_eq!(at(wrong), None, "{wrong}");
        }
        assert!(["", "no key", &key[1..]].iter().all(|k| Service::new("relay.example.com", k).is_err()));
    }

    #[test]
    fn a_token_is_hex_of_the_right_length() {
        let ok = |s: String| Token::try_from(s).is_ok();
        assert!(ok("ab".repeat(32)) && ok("ab".repeat(100)));
        for wrong in ["".into(), "ab".repeat(31), "ab".repeat(101), "ab".repeat(32) + "a", "zz".repeat(32), "é".repeat(32), "../".repeat(22)] {
            assert!(!ok(wrong.clone()), "{wrong}");
        }
        let longest = Notice { token: "ab".repeat(100).try_into().unwrap(), sandbox: false, what: What::Question };
        assert!(serde_json::to_vec(&longest).unwrap().len() <= LONGEST);
    }
}
