//! What a computer says to the push service, which has Apple show a notification on a phone.
//!
//! The service (`relay/push` at the top of the repository) runs on a server, so it hears as little
//! as will do: which phone, and which of four things happened. There is no room for more.

use crate::wire;
use anyhow::{Context, Result, ensure};
use iroh::EndpointAddr;
use iroh::endpoint::{ConnectionError, Endpoint};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Names the protocol in the connection's handshake. Another number: the two cannot talk.
pub const ALPN: &[u8] = b"polaris-push/1";
/// The longest message either side takes, in bytes.
pub const LONGEST: usize = 512;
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

/// Has the service at `service` send a notice. `endpoint`: this computer's own, as the service
/// goes by its key. An error: the service was not reached, or did not take the notice.
pub async fn send(endpoint: &Endpoint, service: EndpointAddr, notice: &Notice) -> Result<Reply> {
    let sending = async {
        let connection = endpoint.connect(service, ALPN).await?;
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
