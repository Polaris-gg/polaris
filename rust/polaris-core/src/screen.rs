//! A screen of its own for the windows an agent opens while it tests an app, so that they do
//! not pop up on the user's.
//!
//! It is an X server (Xwayland) that draws to nowhere: Xwayland wants a Wayland desktop to
//! show itself on, and [`host`] stands in for one without looking at what it is given. Polaris
//! is a client of that server like any other ([`x`]): it reads the picture for the panel, puts
//! the windows in their places and passes on the pointer and the keys.
//!
//! The server only starts when the first program connects, and stops when nothing was open on
//! it for a while. Linux only; [`Screen::open`] fails elsewhere.

#[cfg(target_os = "linux")]
mod host;
#[cfg(target_os = "linux")]
mod x;

use anyhow::Result;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::watch;

pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 800;

/// What a program needs to open its windows there.
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    pub display: String,
    /// The file with the key to it: other users of the computer cannot connect.
    pub auth: PathBuf,
}

impl Seat {
    /// The environment for the agent: what is set, and what is taken out. Toolkits that would
    /// look for a Wayland desktop on their own are told to use X11.
    pub fn env(&self) -> (Vec<(&'static str, String)>, [&'static str; 4]) {
        let x11 = [("GDK_BACKEND", "x11"), ("QT_QPA_PLATFORM", "xcb"), ("SDL_VIDEODRIVER", "x11"), ("SDL_VIDEO_DRIVER", "x11"), ("ELECTRON_OZONE_PLATFORM_HINT", "x11"), ("XDG_SESSION_TYPE", "x11")];
        let mut set: Vec<(&'static str, String)> = x11.map(|(k, v)| (k, v.to_owned())).to_vec();
        set.push(("DISPLAY", self.display.clone()));
        set.push(("XAUTHORITY", self.auth.to_string_lossy().into_owned()));
        (set, ["WAYLAND_DISPLAY", "POLARIS_WAYLAND_DISPLAY", "WAYLAND_SOCKET", "MOZ_ENABLE_WAYLAND"])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub id: u32,
    pub title: String,
}

/// How the screen looks now.
#[derive(Clone, Debug, Default)]
pub struct Look {
    /// The open windows, the one in front last.
    pub windows: Vec<Window>,
    /// `WIDTH` by `HEIGHT` pixels, RGBA. Only kept up to date while somebody looks.
    pub picture: Option<Arc<Vec<u8>>>,
}

/// What the user does on it. Places are in its own pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Move(i16, i16),
    /// A mouse button (1 left, 2 middle, 3 right) goes down or up.
    Button(u8, bool),
    /// Notches of the wheel, up when positive.
    Wheel(i32),
    /// A key by its X11 name ([`sym_of`] for a character), with Shift held or not.
    Key(u32, bool),
    /// Bring a window to the front.
    Raise(u32),
    Close(u32),
}

/// The X11 name of a character.
pub fn sym_of(c: char) -> u32 {
    match c as u32 {
        c @ (0x20..=0x7e | 0xa0..=0xff) => c,
        c => 0x0100_0000 | c,
    }
}

/// Whether a screen can be had on this computer.
pub fn supported() -> bool {
    cfg!(target_os = "linux") && crate::provider::locate_name("Xwayland").is_some()
}

/// Dropping it closes the screen and everything on it.
#[derive(Debug)]
pub struct Screen {
    pub seat: Seat,
    acts: std::sync::mpsc::Sender<Act>,
    looked: Arc<std::sync::Mutex<std::time::Instant>>,
    look: watch::Receiver<Look>,
}

impl Screen {
    #[cfg(not(target_os = "linux"))]
    pub fn open(_keys: &Path) -> Result<Screen> {
        anyhow::bail!("Linux only")
    }

    /// The key to it is kept in the folder `keys`.
    #[cfg(target_os = "linux")]
    pub fn open(keys: &Path) -> Result<Screen> {
        use anyhow::Context;
        let server = crate::provider::locate_name("Xwayland").context("Xwayland is not installed")?;
        let (listener, number) = host::listen()?;
        let place = host::Place::new(number, keys)?;
        let seat = Seat { display: format!(":{number}"), auth: place.auth.clone() };
        let (acts, todo) = std::sync::mpsc::channel();
        let (tell, look) = watch::channel(Look::default());
        let looked = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let seen = looked.clone();
        std::thread::Builder::new().name("screen".into()).spawn(move || host::run(&server, &listener, &place, &todo, &tell, &seen))?;
        Ok(Screen { seat, acts, looked, look })
    }

    pub fn act(&self, act: Act) {
        let _ = self.acts.send(act);
    }

    /// Somebody looks at it: the picture is kept up to date for the next few seconds.
    pub fn looked_at(&self) {
        *self.looked.lock().unwrap() = std::time::Instant::now();
    }

    /// Follows how it looks; ends when the screen is closed.
    pub fn follow(&self) -> watch::Receiver<Look> {
        self.look.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_is_pointed_at_the_screen_and_away_from_the_desktop() {
        let (set, gone) = Seat { display: ":90".into(), auth: "/a".into() }.env();
        assert!(set.contains(&("DISPLAY", ":90".into())) && set.contains(&("XAUTHORITY", "/a".into())));
        assert!(gone.contains(&"WAYLAND_DISPLAY") && gone.contains(&"POLARIS_WAYLAND_DISPLAY"));
    }

    #[test]
    fn characters_have_x11_names() {
        assert_eq!((sym_of('a'), sym_of('é'), sym_of('€')), (0x61, 0xe9, 0x0100_20ac));
    }
}
