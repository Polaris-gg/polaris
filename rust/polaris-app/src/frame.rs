//! The window's frame. On a Mac it is the system's own, as the Electron app's is there
//! (`DesktopWindow.ts`, `titleBarStyle: "hiddenInset"`): its three buttons lie over the page at the
//! top left, and its corners, its line, full screen and tiling come with it. Elsewhere Polaris
//! draws its frame itself.

use crate::app::{App, Msg};
use iced::Task;

/// Whether the window has the system's frame.
pub const FRAMED: bool = cfg!(target_os = "macos");
/// How wide the line around the window is. The system draws its own.
pub const LINE: f32 = if FRAMED { 0.0 } else { 1.0 };
/// Where the first button of a title bar begins beside the system's three
/// (`MACOS_TRAFFIC_LIGHTS_LEFT_INSET`).
const BESIDE: f32 = 90.0;

/// What a Mac makes the window with.
#[cfg(target_os = "macos")]
pub fn made() -> iced::window::settings::PlatformSpecific {
    iced::window::settings::PlatformSpecific { title_hidden: true, titlebar_transparent: true, fullsize_content_view: true }
}

/// The system's buttons stand in the middle of a title bar that is `bar` tall
/// (`trafficLightPosition`).
pub fn follow(bar: f32) {
    #[cfg(target_os = "macos")]
    winit::platform::macos::place_buttons(16.0, f64::from(bar) / 2.0);
    #[cfg(not(target_os = "macos"))]
    let _ = bar;
}

/// Asks whether the window fills the screen: the system's buttons are away then.
pub fn ask() -> Task<Msg> {
    iced::window::latest().and_then(iced::window::mode).map(|mode| Msg::FullScreen(mode == iced::window::Mode::Fullscreen))
}

impl App {
    /// What a title bar in the window's corner leaves free before its first button: `usual`, or the
    /// place of the system's.
    pub(crate) fn corner_left(&self, usual: f32) -> f32 {
        free(FRAMED, self.full_screen, usual)
    }
}

fn free(framed: bool, full_screen: bool, usual: f32) -> f32 {
    if framed && !full_screen { BESIDE } else { usual }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_systems_buttons_have_their_place() {
        assert_eq!([free(false, false, 13.0), free(true, false, 13.0), free(true, true, 13.0)], [13.0, BESIDE, 13.0]);
        // Where the system draws the frame, Polaris draws none.
        assert_eq!(FRAMED, LINE == 0.0);
        assert_eq!(FRAMED, crate::view::CAPTIONS == 0.0);
    }
}
