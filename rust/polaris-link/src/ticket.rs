//! The link that starts a pairing, shown as a QR code: who the host is, where it can be found,
//! and a code that works once.

use anyhow::{Context, Result, bail};
use iroh::{EndpointAddr, EndpointId};
use std::net::SocketAddr;

const START: &str = "polaris://pair?";

/// Where a host is: its key, by which it is known, and addresses to try.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Place {
    pub id: String,
    pub at: Vec<SocketAddr>,
}

impl Place {
    pub(crate) fn addr(&self) -> Result<EndpointAddr> {
        let id: EndpointId = self.id.parse().ok().context("That is not a Polaris computer's key.")?;
        Ok(self.at.iter().fold(EndpointAddr::new(id), |a, ip| a.with_ip_addr(*ip)))
    }
}

/// Who has this can ask to be paired, once and for a few minutes: it is a secret till then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub place: Place,
    pub code: String,
}

impl std::fmt::Display for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{START}id={}&code={}", self.place.id, self.code)?;
        self.place.at.iter().try_for_each(|a| write!(f, "&at={a}"))
    }
}

impl std::str::FromStr for Ticket {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let Some(rest) = s.trim().strip_prefix(START) else { bail!("That is not a Polaris pairing link.") };
        let (mut id, mut code, mut at) = (None, None, vec![]);
        for part in rest.split('&') {
            match part.split_once('=') {
                Some(("id", v)) => id = Some(v.to_owned()),
                Some(("code", v)) => code = Some(v.to_owned()),
                // iOS writes the brackets of an address as signs of a link when it hands one over.
                Some(("at", v)) => at.extend(v.replace("%5B", "[").replace("%5D", "]").parse::<SocketAddr>().ok()),
                // A newer Polaris may say more.
                _ => {}
            }
        }
        let place = Place { id: id.context("The pairing link is not complete.")?, at };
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
        let t = Ticket { place: Place { id, at: vec!["192.168.1.5:47811".parse().unwrap(), "[fd00::1]:9".parse().unwrap()] }, code: "c0de".into() };
        assert_eq!(format!(" {t}&new=1\n").parse::<Ticket>().unwrap(), t);
        let escaped = t.to_string().replace('[', "%5B").replace(']', "%5D");
        assert_eq!(escaped.parse::<Ticket>().unwrap(), t);
        for bad in ["", "https://example.com", "polaris://pair?id=zz&code=1", "polaris://pair?code=1"] {
            assert!(bad.parse::<Ticket>().is_err(), "{bad}");
        }
    }
}
