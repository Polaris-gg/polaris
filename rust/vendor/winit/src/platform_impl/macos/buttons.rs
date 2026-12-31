//! Polaris: where a window's own buttons stand (close, minimize, zoom), for a program that draws
//! its title bar itself. AppKit puts them into the corner of a bar of its own height, and back
//! there whenever it lays that bar out.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use objc2_app_kit::{NSApplication, NSWindow, NSWindowButton, NSWindowStyleMask};
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSPoint};

use super::window::WinitWindow;

/// From the left edge to the first of them, and from the top edge to the middle of all.
static PLACE: Mutex<Option<(f64, f64)>> = Mutex::new(None);
/// Whether there has been a window. Nobody may ask for the application before the event loop has
/// made it.
static WINDOWS: AtomicBool = AtomicBool::new(false);

/// Whether the program has said where they stand.
pub(super) fn placed() -> bool {
    PLACE.lock().unwrap().is_some()
}

pub(crate) fn place_buttons(left: f64, middle: f64) {
    let place = Some((left, middle));
    let before = std::mem::replace(&mut *PLACE.lock().unwrap(), place);
    if before == place || !WINDOWS.load(Ordering::Relaxed) {
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else { return };
    for window in NSApplication::sharedApplication(mtm).windows() {
        if window.is_kind_of::<WinitWindow>() {
            put(&window);
        }
    }
}

/// Puts those of a window into their place.
pub(super) fn put(window: &NSWindow) {
    WINDOWS.store(true, Ordering::Relaxed);
    let Some((left, middle)) = *PLACE.lock().unwrap() else { return };
    // In full screen the bar is the system's.
    if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    let buttons = [
        NSWindowButton::NSWindowCloseButton,
        NSWindowButton::NSWindowMiniaturizeButton,
        NSWindowButton::NSWindowZoomButton,
    ];
    let buttons: Vec<_> =
        buttons.into_iter().filter_map(|one| window.standardWindowButton(one)).collect();
    let [first, second, _] = &buttons[..] else { return };
    let Some(bar) = (unsafe { first.superview() }) else { return };
    let Some(ground) = (unsafe { bar.superview() }) else { return };
    // The bar becomes as tall as the program's, or it would cut the buttons off.
    let mut frame = ground.frame();
    frame.size.height = 2.0 * middle;
    frame.origin.y = window.frame().size.height - frame.size.height;
    unsafe { ground.setFrame(frame) };
    // The gaps between them stay the system's.
    let (size, step) = (first.frame().size, second.frame().origin.x - first.frame().origin.x);
    let y = middle - size.height / 2.0 - bar.frame().origin.y;
    for (i, button) in buttons.iter().enumerate() {
        unsafe { button.setFrameOrigin(NSPoint::new(left + i as f64 * step, y)) };
    }
}
