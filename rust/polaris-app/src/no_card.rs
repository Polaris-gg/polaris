//! Without a graphics card, on a virtual machine or over a remote desktop, the processor paints the
//! window: thirty milliseconds a picture and more, on all of its cores. What only decorates stands
//! still there, as in Calm mode, and what shows that something goes on moves four times a second,
//! so that the computer keeps its time for the agents. What follows the pointer or a key is
//! painted as fast as ever.

use iced::advanced::Shell;
use iced::wgpu;
use iced::window::{self, RedrawRequest};
use iced::{Event, time::Instant};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

/// How long something that moves waits for its next picture there.
const PAUSE: Duration = Duration::from_millis(250);
/// How long after a key or the pointer nothing has to wait: a list rolls on, a menu opens.
const HEARD: Duration = Duration::from_millis(600);

static NO_CARD: AtomicBool = AtomicBool::new(false);
thread_local!(static LAST: Cell<Option<Instant>> = const { Cell::new(None) });

/// Whether the processor has to paint the window.
pub fn known() -> bool {
    NO_CARD.load(Relaxed)
}

/// Finds out, a moment after the start. What a script takes pictures of looks the same everywhere,
/// and every Mac has a card.
pub fn ask() {
    if cfg!(target_os = "macos") || std::env::var_os("POLARIS_SHOT").is_some() {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(2));
        let backend = if cfg!(windows) { wgpu::Backends::DX12 } else { wgpu::Backends::VULKAN };
        let cards = wgpu::Instance::new(&wgpu::InstanceDescriptor { backends: backend, ..Default::default() }).enumerate_adapters(backend);
        NO_CARD.store(software(&cards.iter().map(|card| card.get_info().device_type).collect::<Vec<_>>()), Relaxed);
    });
}

/// `Cpu` is what the painters in software call themselves: Windows' own, and Mesa's on Linux. No
/// answer at all is none: an old card may only know OpenGL.
fn software(cards: &[wgpu::DeviceType]) -> bool {
    !cards.is_empty() && cards.iter().all(|card| *card == wgpu::DeviceType::Cpu)
}

/// Lets what moves by itself wait. For the whole window, after `event` went through it.
pub fn hold<M>(event: &Event, shell: &mut Shell<'_, M>) {
    match event {
        Event::Keyboard(_) | Event::Mouse(_) | Event::Touch(_) => LAST.set(Some(Instant::now())),
        Event::Window(window::Event::RedrawRequested(now)) if known() => {
            let wanted = held(shell.redraw_request(), *now, LAST.get());
            Shell::replace_redraw_request(shell, wanted);
        }
        _ => {}
    }
}

fn held(wanted: RedrawRequest, now: Instant, heard: Option<Instant>) -> RedrawRequest {
    if heard.is_some_and(|at| now.saturating_duration_since(at) < HEARD) { wanted } else { wanted.max(RedrawRequest::At(now + PAUSE)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_with_any_card_is_not_slowed_down() {
        use wgpu::DeviceType::{Cpu, DiscreteGpu, IntegratedGpu, Other, VirtualGpu};
        assert!(software(&[Cpu]) && software(&[Cpu, Cpu]));
        for cards in [&[][..], &[IntegratedGpu, Cpu], &[DiscreteGpu], &[VirtualGpu, Cpu], &[Other]] {
            assert!(!software(cards), "{cards:?}");
        }
    }

    #[test]
    fn what_moves_by_itself_waits_unless_somebody_is_at_it() {
        let now = Instant::now();
        let after = |ms| now + Duration::from_millis(ms);
        let quiet = |wanted| held(wanted, now, None);
        assert_eq!(quiet(RedrawRequest::NextFrame), RedrawRequest::At(after(250)));
        assert_eq!(quiet(RedrawRequest::At(after(16))), RedrawRequest::At(after(250)));
        assert_eq!(quiet(RedrawRequest::At(after(900))), RedrawRequest::At(after(900)));
        assert_eq!(quiet(RedrawRequest::Wait), RedrawRequest::Wait, "nothing moves");
        // A key half a second ago, and one a second ago.
        assert_eq!(held(RedrawRequest::NextFrame, after(500), Some(now)), RedrawRequest::NextFrame);
        assert_eq!(held(RedrawRequest::NextFrame, after(1000), Some(now)), RedrawRequest::At(after(1250)));
    }
}
