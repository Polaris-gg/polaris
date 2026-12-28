//! The link that starts a pairing, shown as a QR code: who the host is, where it can be found,
//! and a code that works once.

use crate::relay::Relay;
use anyhow::{Context, Result, bail};
use iroh::{EndpointAddr, EndpointId};
use std::net::SocketAddr;

const START: &str = "polaris://pair?";

/// Where a host is: its key, by which it is known, addresses to try, and the relay it can be
/// reached through if none of them works. Whoever has it can use the relay: it is not for a log.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Place {
    pub id: String,
    pub at: Vec<SocketAddr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<Relay>,
}

impl Place {
    pub(crate) fn addr(&self) -> Result<EndpointAddr> {
        let id: EndpointId = self.id.parse().ok().context("That is not a Polaris computer's key.")?;
        let addr = self.at.iter().fold(EndpointAddr::new(id), |a, ip| a.with_ip_addr(*ip));
        Ok(match self.relay() {
            Some(relay) => addr.with_relay_url(relay.config()?.url),
            None => addr,
        })
    }

    /// The relay, if this version can use it: a newer Polaris may take other ones.
    pub(crate) fn relay(&self) -> Option<&Relay> {
        self.relay.as_ref().filter(|r| r.config().is_ok())
    }
}

/// Who has this can ask to be paired, once and for a few minutes: it is a secret till then. With a
/// relay in it, it stays one: it has the relay's token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub place: Place,
    pub code: String,
}

impl std::fmt::Display for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{START}id={}&code={}", self.place.id, self.code)?;
        self.place.at.iter().try_for_each(|a| write!(f, "&at={a}"))?;
        // Neither has a character in it that would end it here.
        self.place.relay().map_or(Ok(()), |r| write!(f, "&relay={}&token={}", r.url, r.token))
    }
}

impl std::str::FromStr for Ticket {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let Some(rest) = s.trim().strip_prefix(START) else { bail!("That is not a Polaris pairing link.") };
        // iOS writes the brackets of an address as signs of a link when it hands one over.
        let rest = rest.replace("%5B", "[").replace("%5D", "]");
        let (mut id, mut code, mut at, mut relay, mut token) = (None, None, vec![], None, None);
        for part in rest.split('&') {
            match part.split_once('=') {
                Some(("id", v)) => id = Some(v.to_owned()),
                Some(("code", v)) => code = Some(v.to_owned()),
                Some(("at", v)) => at.extend(v.parse::<SocketAddr>().ok()),
                Some(("relay", v)) => relay = Some(v),
                Some(("token", v)) => token = Some(v),
                // A newer Polaris may say more.
                _ => {}
            }
        }
        let relay = relay.zip(token).and_then(|(url, token)| Relay::new(url, token).ok());
        let place = Place { id: id.context("The pairing link is not complete.")?, at, relay };
        place.addr()?;
        Ok(Ticket { place, code: code.context("The pairing link is not complete.")? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_survives_being_written_down() {
        let id = iroh::SecretKey::generate().public().to_string();
        let mut t = Ticket { place: Place { id: id.clone(), at: vec!["192.168.1.5:47811".parse().unwrap(), "[fd00::1]:9".parse().unwrap()], relay: None }, code: "c0de".into() };
        assert_eq!(t.to_string(), format!("polaris://pair?id={id}&code=c0de&at=192.168.1.5:47811&at=[fd00::1]:9"), "as it was before there were relays");
        assert_eq!(format!(" {t}&new=1\n").parse::<Ticket>().unwrap(), t);
        let escaped = t.to_string().replace('[', "%5B").replace(']', "%5D");
        assert_eq!(escaped.parse::<Ticket>().unwrap(), t);

        t.place.relay = Some(Relay::new("https://relay.example.com:8443", "a-b._~+/9==").unwrap());
        assert_eq!(format!(" {t}&new=1\n").parse::<Ticket>().unwrap(), t);
        assert!(!format!("{t:?}").contains("a-b"), "a log does not get the token");
        // One that this version cannot use, or half of one: the addresses still do.
        for odd in ["&relay=http://relay.example.com&token=t", "&relay=https://relay.example.com", "&token=t"] {
            let t: Ticket = format!("polaris://pair?id={id}&code=c0de&at=[fd00::1]:9{odd}").parse().unwrap();
            assert_eq!((t.place.relay, t.place.at.len()), (None, 1), "{odd}");
        }
        for bad in ["", "https://example.com", "polaris://pair?id=zz&code=1", "polaris://pair?code=1"] {
            assert!(bad.parse::<Ticket>().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_place_without_a_relay_is_written_as_before() {
        let old = r#"{"id":"k","at":["192.168.1.5:47811"]}"#;
        let mut place: Place = serde_json::from_str(old).unwrap();
        assert_eq!((&place.relay, serde_json::to_string(&place).unwrap().as_str()), (&None, old));
        place.relay = Some(Relay::new("https://relay.example.com", "t").unwrap());
        let new = serde_json::to_string(&place).unwrap();
        assert_eq!(new, r#"{"id":"k","at":["192.168.1.5:47811"],"relay":{"url":"https://relay.example.com/","token":"t"}}"#);
        assert_eq!(serde_json::from_str::<Place>(&new).unwrap(), place);
    }
}
