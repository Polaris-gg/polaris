//! Starts Xwayland for a [`super::Screen`] and stands in for the Wayland desktop it wants.

use super::{Act, HEIGHT, Look, WIDTH, x};
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SOCKETS: &str = "/tmp/.X11-unix";
/// Above what desktops use for their own.
const NUMBERS: std::ops::Range<u32> = 90..200;

fn socket(number: u32) -> PathBuf {
    Path::new(SOCKETS).join(format!("X{number}"))
}

/// Takes the first free display number, and the ones a Polaris that crashed left behind.
pub fn listen() -> Result<(UnixListener, u32)> {
    if !Path::new(SOCKETS).is_dir() {
        std::fs::create_dir(SOCKETS)?;
        std::fs::set_permissions(SOCKETS, std::fs::Permissions::from_mode(0o1777))?;
    }
    // Two screens that open at once must not take a number from each other.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    for number in NUMBERS {
        let path = socket(number);
        if let Ok(listener) = UnixListener::bind(&path) {
            return Ok((listener, number));
        }
        // Taken, or left behind. Not found out by connecting: that would start the server of a
        // screen nobody uses.
        let live = std::fs::read_to_string("/proc/net/unix")?;
        if live.lines().any(|l| l.split_whitespace().last().is_some_and(|p| Path::new(p) == path)) {
            continue;
        }
        // Another user's cannot be removed: it is passed over.
        if std::fs::remove_file(&path).is_ok()
            && let Ok(listener) = UnixListener::bind(&path)
        {
            return Ok((listener, number));
        }
    }
    anyhow::bail!("no display number is free")
}

/// The files of a screen; they go with it.
pub struct Place {
    pub number: u32,
    pub auth: PathBuf,
    pub key: [u8; 16],
}

impl Place {
    pub fn new(number: u32, dir: &Path) -> Result<Place> {
        std::fs::create_dir_all(dir)?;
        let auth = dir.join(format!("{number}.auth"));
        let mut key = [0; 16];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut key)?;
        let _ = std::fs::remove_file(&auth);
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&auth)?;
        file.write_all(&authority(number, &key))?;
        Ok(Place { number, auth, key })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(socket(self.number));
        let _ = std::fs::remove_file(&self.auth);
    }
}

/// An Xauthority file with one entry, for any host name.
fn authority(number: u32, key: &[u8]) -> Vec<u8> {
    let mut out = vec![0xff, 0xff];
    for part in [b"".as_slice(), number.to_string().as_bytes(), x::COOKIE, key] {
        out.extend((part.len() as u16).to_be_bytes());
        out.extend(part);
    }
    out
}

/// Whether somebody waits to be let in. The connection itself is left for the server to take.
fn knocked(listener: &UnixListener, wait: Duration) -> bool {
    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }
    unsafe extern "C" {
        fn poll(fds: *mut PollFd, count: std::ffi::c_ulong, timeout: i32) -> i32;
    }
    const POLLIN: i16 = 1;
    let mut fd = PollFd { fd: listener.as_raw_fd(), events: POLLIN, revents: 0 };
    // SAFETY: one entry, alive for the call, as poll(2) wants it.
    unsafe { poll(&mut fd, 1, wait.as_millis() as i32) > 0 }
}

/// The life of a screen: a server whenever somebody wants one, until the [`super::Screen`] is
/// dropped.
pub fn run(server: &Path, listener: &UnixListener, place: &Place, acts: &Receiver<Act>, tell: &tokio::sync::watch::Sender<Look>, looked: &Arc<Mutex<Instant>>) {
    loop {
        // What was done on a screen that is off is nothing.
        loop {
            match acts.try_recv() {
                Ok(_) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if !knocked(listener, Duration::from_millis(500)) {
            continue;
        }
        let ended = serve(server, listener, place, acts, tell, looked);
        tell.send_replace(Look::default());
        if ended.is_err() && knocked(listener, Duration::ZERO) {
            // The server does not start: whoever waits for it is turned away instead of let hang.
            drop(listener.accept());
        }
    }
}

fn serve(server: &Path, listener: &UnixListener, place: &Place, acts: &Receiver<Act>, tell: &tokio::sync::watch::Sender<Look>, looked: &Arc<Mutex<Instant>>) -> Result<()> {
    let (ours, theirs) = UnixStream::pair()?;
    // It gets the socket it listens on as its input, and its way to the desktop as its output.
    let mut child = crate::platform::cmd(server)
        .arg(format!(":{}", place.number))
        .args(["-listenfd", "0", "-geometry", &format!("{WIDTH}x{HEIGHT}"), "-shm", "-nolisten", "tcp", "-noreset", "-auth"])
        .arg(&place.auth)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .env("WAYLAND_SOCKET", "1")
        .stdin(Stdio::from(OwnedFd::from(listener.try_clone()?)))
        .stdout(Stdio::from(OwnedFd::from(theirs)))
        .stderr(Stdio::null())
        .spawn()
        .context("Xwayland did not start")?;
    let desk = ours.try_clone()?;
    std::thread::spawn(move || {
        let _ = desktop(&desk);
        let _ = desk.shutdown(std::net::Shutdown::Both);
    });
    let ended = x::Client::connect(&socket(place.number), &place.key).and_then(|mut c| c.run(acts, tell, looked));
    // Without its desktop the server ends by itself, and with it the programs on it.
    let _ = ours.shutdown(std::net::Shutdown::Both);
    for _ in 0..20 {
        if child.try_wait()?.is_some() {
            return ended;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    child.wait()?;
    ended
}

/// What this desktop has, as (interface, version). The registry's names are the places from 1.
const HAS: [(&str, u32); 5] = [("wl_compositor", 5), ("wl_shm", 1), ("xdg_wm_base", 3), ("wl_output", 3), ("wl_seat", 5)];

fn event(mut to: &UnixStream, object: u32, op: u32, args: &[u8]) -> std::io::Result<()> {
    let mut out = object.to_ne_bytes().to_vec();
    out.extend((((8 + args.len()) as u32) << 16 | op).to_ne_bytes());
    out.extend(args);
    to.write_all(&out)
}

fn ints(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

fn string(s: &str) -> Vec<u8> {
    let mut out = ints(&[s.len() as u32 + 1]);
    out.extend(s.as_bytes());
    out.resize(out.len() + 4 - s.len() % 4, 0);
    out
}

/// Answers Xwayland as a desktop would, as far as it waits for answers. The pictures it hands
/// over are given back unseen (their file descriptors are closed as they are not asked for):
/// Polaris reads the screen as an X11 client.
fn desktop(mut stream: &UnixStream) -> std::io::Result<()> {
    let mut objects: HashMap<u32, &'static str> = HashMap::from([(1, "wl_display")]);
    let (mut held, mut chunk) = (Vec::new(), [0; 16384]);
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        held.extend(&chunk[..n]);
        while held.len() >= 8 {
            let word = |i: usize| held.get(i * 4..i * 4 + 4).map_or(0, |b| u32::from_ne_bytes(b.try_into().unwrap()));
            let (object, op, len) = (word(0), word(1) & 0xffff, (word(1) >> 16) as usize);
            if len < 8 {
                return Ok(());
            }
            if held.len() < len {
                break;
            }
            let (first, last) = (word(2), word(len / 4 - 1));
            match (objects.get(&object).copied().unwrap_or_default(), op) {
                // sync: done at once.
                ("wl_display", 0) => {
                    event(stream, first, 0, &ints(&[0]))?;
                    event(stream, 1, 1, &ints(&[first]))?;
                }
                ("wl_display", 1) => {
                    objects.insert(first, "wl_registry");
                    for (i, (name, version)) in HAS.iter().enumerate() {
                        event(stream, first, 0, &[ints(&[i as u32 + 1]), string(name), ints(&[*version])].concat())?;
                    }
                }
                ("wl_registry", 0) => {
                    let Some((name, _)) = HAS.get((first as usize).wrapping_sub(1)) else { return Ok(()) };
                    objects.insert(last, name);
                    match *name {
                        "wl_shm" => {
                            event(stream, last, 0, &ints(&[0]))?;
                            event(stream, last, 0, &ints(&[1]))?;
                        }
                        "wl_output" => {
                            event(stream, last, 0, &[ints(&[0, 0, 300, 190, 0]), string("Polaris"), string("Tests"), ints(&[0])].concat())?;
                            event(stream, last, 1, &ints(&[1, WIDTH, HEIGHT, 60000]))?;
                            event(stream, last, 2, &[])?;
                        }
                        // A seat with neither pointer nor keyboard.
                        "wl_seat" => event(stream, last, 0, &ints(&[0]))?,
                        _ => {}
                    }
                }
                ("wl_compositor", 0) => drop(objects.insert(first, "wl_surface")),
                ("wl_shm", 0) => drop(objects.insert(first, "wl_shm_pool")),
                ("wl_shm_pool", 0) => drop(objects.insert(first, "wl_buffer")),
                ("xdg_wm_base", 2) => drop(objects.insert(first, "xdg_surface")),
                // A window: it may have the size it likes.
                ("xdg_surface", 1) => {
                    event(stream, first, 0, &ints(&[0, 0, 0]))?;
                    event(stream, object, 0, &ints(&[1]))?;
                }
                // A picture: used, and free again.
                ("wl_surface", 1) if first != 0 => event(stream, first, 0, &[])?,
                // The next one may come.
                ("wl_surface", 3) => {
                    event(stream, first, 0, &ints(&[0]))?;
                    event(stream, 1, 1, &ints(&[first]))?;
                }
                _ => {}
            }
            held.drain(..len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_strings_end_in_a_zero_and_fill_their_words() {
        assert_eq!(string("abc"), [&4u32.to_ne_bytes()[..], b"abc\0"].concat());
        assert_eq!(string("abcd"), [&5u32.to_ne_bytes()[..], b"abcd\0\0\0\0"].concat());
    }

    #[test]
    fn the_key_file_has_one_entry() {
        assert_eq!(authority(90, &[7, 8]), [b"\xff\xff\0\0\0\x0290\0\x12MIT-MAGIC-COOKIE-1\0\x02".as_slice(), &[7, 8]].concat());
    }
}
