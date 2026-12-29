//! The web pages this computer serves itself, for the empty tab of the browser: what listens here,
//! and whether a page comes from it.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

/// How long a server may take to answer.
const PATIENCE: Duration = Duration::from_secs(1);
/// How long an answer counts, as long as the same program listens.
const KEPT: Duration = Duration::from_secs(15);
/// How many are asked at once.
const AT_ONCE: usize = 16;

/// A program that waits for connections from this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listener {
    /// Where it can be reached.
    pub at: SocketAddr,
    pub process: Option<u32>,
    pub name: Option<String>,
}

impl Listener {
    /// `None`: it does not listen to this computer, only to a network.
    pub fn new(address: IpAddr, port: u16, process: Option<u32>, name: Option<String>) -> Option<Listener> {
        let at = match address {
            IpAddr::V4(a) if a.is_unspecified() || a == Ipv4Addr::LOCALHOST => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(a) if a.is_unspecified() || a == Ipv6Addr::LOCALHOST => IpAddr::V6(Ipv6Addr::LOCALHOST),
            _ => return None,
        };
        (port != 0).then(|| Listener { at: SocketAddr::new(at, port), process: process.filter(|&p| p != 0), name: name.filter(|n| !n.is_empty()) })
    }
}

/// A server that has a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub url: String,
    pub port: u16,
    /// The program's name, where it is known.
    pub name: Option<String>,
}

/// Looks for them again and again, and asks nobody twice within a short time.
#[derive(Default)]
pub struct Scan {
    known: HashMap<(SocketAddr, Option<u32>), (bool, Instant)>,
}

impl Scan {
    /// Those there are now, by their ports. `wanted`: addresses to use for theirs. It blocks its
    /// thread for a second or two.
    pub fn look(&mut self, wanted: &[String]) -> Vec<Site> {
        let now = Instant::now();
        self.known.retain(|_, (_, at)| now.duration_since(*at) < KEPT);
        let all = crate::platform::listeners();
        let new: Vec<&Listener> = all.iter().filter(|l| !self.known.contains_key(&(l.at, l.process))).collect();
        for some in new.chunks(AT_ONCE) {
            let answers: Vec<bool> = std::thread::scope(|s| {
                let asked: Vec<_> = some.iter().map(|l| s.spawn(|| has_page(l.at))).collect();
                asked.into_iter().map(|a| a.join().unwrap_or(false)).collect()
            });
            self.known.extend(some.iter().zip(answers).map(|(l, page)| ((l.at, l.process), (page, Instant::now()))));
        }
        sites(all.iter().filter(|l| self.known.get(&(l.at, l.process)).is_some_and(|(page, _)| *page)), wanted)
    }
}

fn sites<'a>(found: impl Iterator<Item = &'a Listener>, wanted: &[String]) -> Vec<Site> {
    let mut sites: Vec<Site> = Vec::new();
    for l in found {
        let port = l.at.port();
        if sites.iter().any(|s| s.port == port) {
            continue;
        }
        let url = wanted.iter().find(|url| local_port(url) == Some(port)).cloned().unwrap_or_else(|| format!("http://localhost:{port}"));
        sites.push(Site { url, port, name: l.name.clone() });
    }
    sites.sort_by_key(|s| s.port);
    sites
}

/// The port of an address on this computer.
fn local_port(url: &str) -> Option<u16> {
    let rest = url.strip_prefix("http://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) if !port.ends_with(']') => (name, port.parse().ok()?),
        _ => (host, 80),
    };
    ["localhost", "127.0.0.1", "0.0.0.0", "[::1]", "[::]"].iter().any(|h| name.eq_ignore_ascii_case(h)).then_some(port)
}

/// Whether a page comes from there, or the word that it is somewhere else.
fn has_page(at: SocketAddr) -> bool {
    let end = Instant::now() + PATIENCE;
    let Ok(mut line) = TcpStream::connect_timeout(&at, PATIENCE) else { return false };
    let ask = format!("GET / HTTP/1.1\r\nHost: localhost:{}\r\nAccept: text/html\r\nConnection: close\r\n\r\n", at.port());
    if line.set_write_timeout(Some(PATIENCE)).is_err() || line.write_all(ask.as_bytes()).is_err() {
        return false;
    }
    let mut head = Vec::new();
    let mut some = [0; 2048];
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || head.len() > 1 << 16 || line.set_read_timeout(Some(left)).is_err() {
            return false;
        }
        match line.read(&mut some) {
            Ok(0) | Err(_) => return is_page(&head),
            Ok(n) => head.extend_from_slice(&some[..n]),
        }
        if head.windows(4).any(|w| w == b"\r\n\r\n") {
            return is_page(&head);
        }
    }
}

fn is_page(head: &[u8]) -> bool {
    let head = String::from_utf8_lossy(head);
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    if !first.next().is_some_and(|v| v.starts_with("HTTP/")) {
        return false;
    }
    let code: u16 = first.next().and_then(|c| c.parse().ok()).unwrap_or_default();
    let field = |name: &str| lines.clone().take_while(|l| !l.is_empty()).filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_ascii_lowercase());
    match code {
        301..=303 | 307 | 308 => field("location").is_some_and(|to| !to.is_empty()),
        204 | 205 => false,
        200..=299 => field("content-type").is_some_and(|kind| matches!(kind.split(';').next().unwrap_or_default().trim(), "text/html" | "application/xhtml+xml")),
        _ => false,
    }
}

/// Reads Linux's lists of connections (`/proc/net/tcp`, `tcp6`): who listens, with the number of
/// the socket.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn of_proc(list: &str) -> Vec<(IpAddr, u16, u64)> {
    let one = |line: &str| {
        let mut words = line.split_whitespace();
        let (at, state) = (words.nth(1)?, words.nth(1)?);
        let socket = words.nth(5)?.parse().ok()?;
        let (address, port) = at.split_once(':')?;
        // The address is in the computer's own order, four bytes at a time.
        let parts: Vec<[u8; 4]> = (0..address.len() / 8).filter_map(|n| Some(u32::from_str_radix(address.get(n * 8..n * 8 + 8)?, 16).ok()?.to_ne_bytes())).collect();
        let address = match parts[..] {
            [four] => IpAddr::from(four),
            [a, b, c, d] => {
                let mut all = [0; 16];
                for (to, from) in all.chunks_mut(4).zip([a, b, c, d]) {
                    to.copy_from_slice(&from);
                }
                IpAddr::from(all)
            }
            _ => return None,
        };
        (state == "0A").then_some((address, u16::from_str_radix(port, 16).ok()?, socket))
    };
    list.lines().skip(1).filter_map(one).collect()
}

/// Reads what `lsof -F pcn` says of who listens.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn of_lsof(said: &str) -> Vec<Listener> {
    let (mut process, mut name) = (None, None);
    let mut all = Vec::new();
    for line in said.lines() {
        let Some((tag, value)) = line.split_at_checked(1) else { continue };
        match tag {
            "p" => (process, name) = (value.parse().ok(), None),
            "c" => name = Some(value.trim().to_owned()),
            "n" => {
                let Some((address, port)) = value.split(' ').next().unwrap_or_default().rsplit_once(':') else { continue };
                let addresses: &[IpAddr] = match address {
                    // It says so for both kinds of address.
                    "*" => &[IpAddr::V4(Ipv4Addr::UNSPECIFIED), IpAddr::V6(Ipv6Addr::UNSPECIFIED)],
                    _ => match address.trim_matches(['[', ']']).parse() {
                        Ok(a) => &[a],
                        Err(_) => continue,
                    },
                };
                all.extend(addresses.iter().filter_map(|&a| Listener::new(a, port.parse().ok()?, process, name.clone())));
            }
            _ => {}
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Answers everybody with the same words.
    fn serve(answer: &'static str) -> SocketAddr {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut line in server.incoming().flatten() {
                let _ = line.read(&mut [0; 1024]);
                let _ = line.write_all(answer.as_bytes());
            }
        });
        at
    }

    #[test]
    fn what_listens_here_and_has_a_page_is_found() {
        let page = serve("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>");
        let data = serve("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{}");
        let mut scan = Scan::default();
        let found = scan.look(&[]);
        let of = |at: SocketAddr| found.iter().find(|s| s.port == at.port());
        assert_eq!(of(page).map(|s| s.url.clone()), Some(format!("http://localhost:{}", page.port())), "{found:?}");
        assert!(of(data).is_none());
        // This program's own name is known everywhere.
        assert!(of(page).unwrap().name.as_ref().is_some_and(|n| !n.is_empty()), "{found:?}");
        assert!(scan.known.len() >= 2);
    }

    #[test]
    fn a_page_or_the_way_to_one_counts() {
        let with = |head: &str| is_page(head.replace('\n', "\r\n").as_bytes());
        assert!(with("HTTP/1.1 200 OK\ncontent-type: text/html\n\n<p>"));
        assert!(with("HTTP/1.0 200 OK\nServer: x\nContent-Type:Text/HTML;charset=utf-8\n\n"));
        assert!(with("HTTP/1.1 302 Found\nLocation: /login\n\n"));
        for no in [
            "HTTP/1.1 302 Found\n\n",
            "HTTP/1.1 200 OK\ncontent-type: application/json\n\n",
            "HTTP/1.1 200 OK\n\ncontent-type: text/html",
            "HTTP/1.1 204 No Content\ncontent-type: text/html\n\n",
            "HTTP/1.1 404 Not Found\ncontent-type: text/html\n\n",
            "SSH-2.0-OpenSSH_9.6\n",
            "",
        ] {
            assert!(!with(no), "{no}");
        }
    }

    #[test]
    fn one_that_does_not_answer_holds_nobody_up_for_long() {
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let since = Instant::now();
        assert!(!has_page(silent.local_addr().unwrap()));
        assert!(since.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_projects_own_address_is_used_for_its_port() {
        let here = |port, name: &str| Listener::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port, Some(7), Some(name.into())).unwrap();
        let found = [here(5173, "node"), here(3000, "ruby"), here(3000, "other")];
        let wanted = ["https://example.com:3000/".to_owned(), "http://localhost:5173/admin".into()];
        let sites = sites(found.iter(), &wanted);
        assert_eq!(sites.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(), ["http://localhost:3000", "http://localhost:5173/admin"]);
        assert_eq!(sites[0].name.as_deref(), Some("ruby"));
        assert_eq!(local_port("http://[::1]:8080/a"), Some(8080));
        assert_eq!(local_port("http://127.0.0.1"), Some(80));
        assert_eq!(local_port("http://192.168.0.2:80"), None);
    }

    #[test]
    fn only_what_this_computer_can_reach_is_listed() {
        assert!(Listener::new("192.168.1.4".parse().unwrap(), 80, None, None).is_none());
        assert_eq!(Listener::new("::".parse().unwrap(), 80, Some(0), Some(String::new())), Some(Listener { at: "[::1]:80".parse().unwrap(), process: None, name: None }));
    }

    #[cfg(target_endian = "little")]
    #[test]
    fn linux_lists_are_read() {
        let four = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 0100007F:1435 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 41235 1 0000000000000000 100 0 0 10 0\n   1: 0100007F:1435 0100007F:C350 01 00000000:00000000 00:00000000 00000000  1000        0 41299 1 0000000000000000 20 4 30 10 -1\n";
        assert_eq!(of_proc(four), [("127.0.0.1".parse().unwrap(), 5173, 41235)]);
        let six = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 00000000000000000000000001000000:0BB8 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 52001 1 0000000000000000 100 0 0 10 0\n";
        assert_eq!(of_proc(six), [("::1".parse().unwrap(), 3000, 52001)]);
        assert!(of_proc("").is_empty() && of_proc("x\nshort line\n").is_empty());
    }

    #[test]
    fn what_lsof_says_is_read() {
        let said = "p412\ncnode\nf21\nn*:5173\nf22\nn[::1]:3000\np500\ncPostgres\nf7\nn127.0.0.1:5432 (LISTEN)\nf8\nn192.168.1.10:9000\n";
        let all = of_lsof(said);
        let short: Vec<_> = all.iter().map(|l| (l.at.to_string(), l.process, l.name.as_deref().unwrap_or_default())).collect();
        let node = |at: &str| (at.to_owned(), Some(412), "node");
        assert_eq!(short, [node("127.0.0.1:5173"), node("[::1]:5173"), node("[::1]:3000"), ("127.0.0.1:5432".into(), Some(500), "Postgres")]);
    }
}
