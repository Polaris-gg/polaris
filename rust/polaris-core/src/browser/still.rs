//! How a page looks in the end. The browser leaves out the pictures of what happens while two are
//! on their way to us, and does not make up for it: a page that moved fast would be seen at one of
//! its steps for as long as it does not move again. So once it is still, one more picture is taken.

use super::{Tab, Talk};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A page is still when there was no picture of it for this long.
const STILL: Duration = Duration::from_millis(150);
/// Pictures that come after each other this fast can have been on their way together. Those of a
/// caret, which blinks twice a second, are not.
const TOGETHER: Duration = Duration::from_millis(300);

/// How many pictures of each page came after each other, and when the last one did.
#[derive(Default)]
struct Moving(BTreeMap<Tab, (u32, Instant)>);

impl Moving {
    fn came(&mut self, tab: Tab, now: Instant) {
        let (count, at) = self.0.entry(tab).or_insert((0, now));
        *count = if now.duration_since(*at) < TOGETHER { *count + 1 } else { 1 };
        *at = now;
    }

    /// The pages that are still by now, and may look different from their last picture.
    fn still(&mut self, now: Instant) -> Vec<Tab> {
        let still = self.0.iter_mut().filter(|(_, (count, at))| *count > 1 && now.duration_since(*at) >= STILL);
        still.map(|(tab, (count, _))| (*count = 0, *tab).1).collect()
    }

    /// When the next one can be.
    fn next(&self) -> Option<Instant> {
        self.0.values().filter(|(count, _)| *count > 1).map(|(_, at)| *at + STILL).min()
    }
}

/// Watches the pages whose pictures it is told of, until nobody can tell it any more.
pub(super) fn watch(talk: Arc<Mutex<Talk>>) -> Sender<Tab> {
    let (tell, pictures) = mpsc::channel();
    std::thread::spawn(move || {
        let mut moving = Moving::default();
        loop {
            let wait = moving.next().map_or(Duration::MAX, |at| at.saturating_duration_since(Instant::now()));
            match pictures.recv_timeout(wait) {
                Ok(tab) => moving.came(tab, Instant::now()),
                Err(RecvTimeoutError::Timeout) => moving.still(Instant::now()).into_iter().for_each(|tab| talk.lock().unwrap().renew(tab)),
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    tell
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_moved_is_looked_at_once_more_when_it_is_still() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut moving = Moving::default();
        moving.came(1, at(0));
        assert_eq!((moving.next(), moving.still(at(9000))), (None, vec![]), "nothing was left out after one picture");
        // It moves, and another one beside it.
        for ms in [9000, 9040, 9080] {
            moving.came(1, at(ms));
        }
        moving.came(2, at(9010));
        moving.came(2, at(9100));
        assert_eq!((moving.next(), moving.still(at(9200))), (Some(at(9230)), vec![]));
        assert_eq!((moving.still(at(9230)), moving.still(at(9260)), moving.next()), (vec![1], vec![2], None));
        // The picture that was asked for is one alone, and so are those of a caret.
        for ms in [9240, 9560, 10_090, 10_620] {
            moving.came(1, at(ms));
            assert_eq!(moving.still(at(ms + 290)), [0; 0], "{ms}");
        }
        // Something moved while that picture was on its way.
        moving.came(1, at(10_700));
        assert_eq!(moving.still(at(10_850)), [1]);
    }
}
