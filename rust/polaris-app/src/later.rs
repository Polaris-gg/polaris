//! Pictures of the graphics card whose shaders take its compiler long: on Windows up to a second
//! each. They are made beside the window, which is there without them until then.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// How long one takes to come up once it is made.
const FADE: Duration = Duration::from_millis(400);

static AT_WORK: AtomicUsize = AtomicUsize::new(0);

/// Whether one of them is on its way: the window is to be drawn again.
pub fn at_work() -> bool {
    AT_WORK.load(Relaxed) > 0
}

struct Work;

impl Work {
    fn begin() -> Self {
        AT_WORK.fetch_add(1, Relaxed);
        Self
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        AT_WORK.fetch_sub(1, Relaxed);
    }
}

pub struct Later<T>(Arc<OnceLock<(T, Instant)>>);

impl<T: Send + Sync + 'static> Later<T> {
    pub fn new(make: impl FnOnce() -> T + Send + 'static) -> Self {
        let there = Arc::new(OnceLock::new());
        let (to, work) = (there.clone(), Work::begin());
        std::thread::spawn(move || {
            let _ = to.set((make(), Instant::now()));
            std::thread::sleep(FADE);
            drop(work);
        });
        Self(there)
    }

    /// It, once it is made, and how much of it shows by now.
    pub fn get(&self) -> Option<(&T, f32)> {
        let (made, since) = self.0.get()?;
        Some((made, (since.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_up_once_it_is_made() {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let later = Later::new(move || {
            wait.recv().unwrap();
            7
        });
        assert!(later.get().is_none() && at_work());
        go.send(()).unwrap();
        let since = Instant::now();
        let first = loop {
            if let Some((made, shows)) = later.get() {
                break (*made, shows);
            }
            assert!(since.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(first.0, 7);
        std::thread::sleep(FADE);
        assert_eq!(later.get(), Some((&7, 1.0)));
    }
}
