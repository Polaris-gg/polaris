//! Addresses as they are typed, shown and remembered.

use super::*;

/// So many of the pages a project had open are kept, and so much of a title.
pub(super) const VISITS: usize = 50;

pub(super) const TITLE: usize = 512;

/// The address somebody means with what they typed.
pub fn address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() || typed.contains(char::is_whitespace) {
        return None;
    }
    if let Some((scheme, rest)) = typed.split_once("://") {
        let web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
        return (web && !rest.is_empty()).then(|| typed.to_owned());
    }
    // A port alone is one of this computer.
    if typed.trim_start_matches(':').parse::<u16>().is_ok() {
        return Some(format!("http://localhost:{}", typed.trim_start_matches(':')));
    }
    let host = typed.split(['/', '?', '#']).next().unwrap_or_default();
    let name = if host.starts_with('[') { host.split_inclusive(']').next().unwrap_or(host) } else { host.split(':').next().unwrap_or(host) };
    let here = ["localhost", "127.0.0.1", "0.0.0.0", "[::1]", "[::]"].iter().any(|h| name.eq_ignore_ascii_case(h)) || name.to_ascii_lowercase().ends_with(".localhost");
    (!name.is_empty()).then(|| format!("{}://{typed}", if here { "http" } else { "https" }))
}

/// The two parts of a web address without the sign-in that can be between them: its scheme, and the
/// site with what follows.
pub(super) fn parts(url: &str) -> Option<(&str, &str)> {
    let at = url.find("://")? + 3;
    let (scheme, rest) = url.split_at(at);
    let web = scheme.eq_ignore_ascii_case("http://") || scheme.eq_ignore_ascii_case("https://");
    let site = rest.split(['/', '?', '#']).next().unwrap_or_default();
    web.then(|| (scheme, &rest[site.rfind('@').map_or(0, |at| at + 1)..]))
}

/// The site of an address, with its port. Empty: it is none of the web.
pub fn host(url: &str) -> &str {
    parts(url).and_then(|(_, rest)| rest.split(['/', '?', '#']).next()).unwrap_or_default()
}

/// An address in short, without what says nothing: `localhost:3000/a`.
pub fn label(url: &str) -> &str {
    let Some((_, rest)) = parts(url) else { return url };
    rest.strip_suffix('/').filter(|site| !site.contains(['/', '?', '#'])).unwrap_or(rest)
}

/// A page that a project had open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visit {
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// When that was, in seconds.
    pub at: u64,
}

/// Puts a page on top of a list of them. Each is there once, and never with a password in it.
pub fn remember(visits: &mut Vec<Visit>, url: &str, title: &str, at: u64) {
    let Some((scheme, rest)) = parts(url) else { return };
    let url = format!("{scheme}{rest}");
    let before = visits.iter().position(|v| v.url == url).map(|n| visits.remove(n));
    let title = if title.is_empty() { before.map(|v| v.title).unwrap_or_default() } else { title.chars().take(TITLE).collect() };
    visits.insert(0, Visit { url, title, at });
    visits.truncate(VISITS);
}
