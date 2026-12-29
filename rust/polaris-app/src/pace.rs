//! From something that goes on beside the window (a shell, a page) to the window: what it says
//! comes at once, but that there is something new to draw comes no more than once a frame.

use crate::app::Msg;
use iced::Task;
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// Something new is drawn no more often than this.
const FRAME: Duration = Duration::from_millis(16);

/// The end that speaks. What it says is heard until the last of its copies is gone.
pub struct Pace<T> {
    out: UnboundedSender<T>,
    /// The window is told that there is something new, and has not drawn it yet.
    due: Arc<AtomicBool>,
    fresh: fn(&T) -> bool,
}

impl<T> Clone for Pace<T> {
    fn clone(&self) -> Self {
        Pace { out: self.out.clone(), due: self.due.clone(), fresh: self.fresh }
    }
}

impl<T> Pace<T> {
    pub fn say(&self, what: T) {
        if !(self.fresh)(&what) || !self.due.swap(true, Ordering::Relaxed) {
            let _ = self.out.send(what);
        }
    }
}

/// `fresh`: it only says that there is something new to draw.
fn stream<T: Send + 'static, M: Send + 'static>(fresh: fn(&T) -> bool, msg: impl Fn(T) -> M + Send + 'static) -> (Pace<T>, impl Stream<Item = M>) {
    let (out, mut said) = unbounded_channel();
    let pace = Pace { out, due: Arc::default(), fresh };
    // Not the whole of it: the stream would keep itself alive.
    let due = pace.due.clone();
    let stream = iced::stream::channel(4, async move |mut to: Sender<M>| {
        let mut told: Option<Instant> = None;
        while let Some(what) = said.recv().await {
            if fresh(&what) {
                let wait = told.map_or(Duration::ZERO, |at| FRAME.saturating_sub(at.elapsed()));
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                told = Some(Instant::now());
                due.store(false, Ordering::Relaxed);
            }
            if to.send(msg(what)).await.is_err() {
                break;
            }
        }
    });
    (pace, stream)
}

/// What is said to the one is a message to the window through the other.
pub fn paced<T: Send + 'static>(fresh: fn(&T) -> bool, msg: impl Fn(T) -> Msg + Send + 'static) -> (Pace<T>, Task<Msg>) {
    let (pace, stream) = stream(fresh, msg);
    (pace, Task::run(stream, |msg| msg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::futures::StreamExt;

    #[test]
    fn what_changes_fast_is_drawn_once_a_frame() {
        let (pace, said) = stream(Option::is_none, |what: Option<u32>| what);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        runtime.block_on(async {
            let writes = std::thread::spawn(move || {
                pace.say(Some(1));
                let begun = Instant::now();
                while begun.elapsed() < Duration::from_millis(200) {
                    pace.say(None);
                }
                pace.clone().say(Some(2));
            });
            let mut told: Vec<Option<u32>> = Box::pin(said).collect().await;
            writes.join().unwrap();
            assert_eq!((told.remove(0), told.pop()), (Some(1), Some(Some(2))), "what it says is all there, and in its order");
            assert!((2..=14).contains(&told.len()) && told.iter().all(Option::is_none), "{told:?}");
        });
    }
}
