//! How a page looks in the end. The browser leaves out what happens while a few pictures of it are on
//! their way to us, and does not make up for it: a page that moved fast would be seen at one of its
//! steps for as long as it does not move again. So when others were on their way as the last picture
//! was taken, one more is taken once the page is still.

use super::{Tab, Talk};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A page is still when there was no picture of it for this long.
const STILL: Duration = Duration::from_millis(150);

/// The time as browsers tell it.
pub(super) fn clock() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

/// When the pictures of a page were taken, by the browser's clock.
#[derive(Default)]
pub(super) struct Taken {
    /// The newest one.
    last: f64,
    /// How many the browser may still take for being on their way, and when it heard last that one
    /// is here.
    unheard: u32,
    heard: f64,
    /// Since when there is to be a new one.
    anew: Option<f64>,
}

impl Taken {
    /// A picture came. Whether it is the newest, as one that is made faster overtakes others, and
    /// whether something may have been left out after the newest.
    pub(super) fn came(&mut self, taken: Option<f64>, now: f64) -> (bool, bool) {
        // How far the browser's clock can be from ours.
        const APART: f64 = 0.05;
        self.unheard += 1;
        let at = taken.unwrap_or(now - 0.3);
        if taken.is_some() && at < self.last {
            // It was on its way when the newest was taken.
            return (false, true);
        }
        self.last = at;
        // The one that was asked for is all there is.
        if self.anew.take_if(|since| at + APART >= *since).is_some() {
            return (true, false);
        }
        (true, self.unheard > 1 || at < self.heard + APART)
    }

    /// The browser heard that one is here.
    pub(super) fn heard(&mut self, now: f64) {
        (self.unheard, self.heard) = (self.unheard.saturating_sub(1), now);
    }

    /// A new one was asked for.
    pub(super) fn renewed(&mut self, now: f64) {
        self.anew = Some(now);
    }
}

/// The pages that may look different from their last picture, and when that one came.
#[derive(Default)]
struct Moving(BTreeMap<Tab, Instant>);

impl Moving {
    fn came(&mut self, tab: Tab, unsure: bool, now: Instant) {
        match unsure {
            true => drop(self.0.insert(tab, now)),
            false => drop(self.0.remove(&tab)),
        }
    }

    /// Those of them that are still by now.
    fn still(&mut self, now: Instant) -> Vec<Tab> {
        let still: Vec<Tab> = self.0.iter().filter(|(_, at)| now.duration_since(**at) >= STILL).map(|(tab, _)| *tab).collect();
        self.0.retain(|tab, _| !still.contains(tab));
        still
    }

    /// When the next one can be.
    fn next(&self) -> Option<Instant> {
        self.0.values().map(|at| *at + STILL).min()
    }
}

/// Watches the pages whose pictures it is told of, until nobody can tell it any more.
pub(super) fn watch(talk: Arc<Mutex<Talk>>) -> Sender<(Tab, bool)> {
    let (tell, pictures) = mpsc::channel();
    std::thread::spawn(move || {
        let mut moving = Moving::default();
        loop {
            let wait = moving.next().map_or(Duration::MAX, |at| at.saturating_duration_since(Instant::now()));
            match pictures.recv_timeout(wait) {
                Ok((tab, unsure)) => moving.came(tab, unsure, Instant::now()),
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
    fn a_picture_is_the_last_word_when_nothing_was_left_out_after_it() {
        let mut page = Taken::default();
        // One alone, and one that was taken when the browser had long heard of it, as those of a caret.
        assert_eq!(page.came(Some(100.0), 100.1), (true, false));
        page.heard(100.12);
        assert_eq!(page.came(Some(100.5), 100.6), (true, false));
        // This one came before the browser heard of the last, and the next was taken before that.
        assert_eq!(page.came(Some(100.55), 100.7), (true, true));
        page.heard(100.62);
        page.heard(100.72);
        assert_eq!(page.came(Some(100.7), 100.8), (true, true));
        page.heard(100.82);
        // A small one is made faster than a large one before it. That one comes too late then, and
        // tells that more than the small one was on its way.
        assert_eq!((page.came(Some(102.0), 102.1), page.came(Some(101.99), 102.4)), ((true, false), (false, true)));
        // The one that was asked for is all there is, whatever the browser heard.
        page.renewed(102.3);
        assert_eq!((page.came(Some(102.2), 102.5), page.came(Some(102.31), 102.5), page.anew), ((true, true), (true, false), None));
        // A browser that does not say when.
        let mut page = Taken { heard: 200.0, ..Taken::default() };
        assert_eq!(page.came(None, 200.2), (true, true));
        page.heard(200.21);
        assert_eq!(page.came(None, 201.0), (true, false));
    }

    #[test]
    fn a_page_is_looked_at_once_more_when_it_is_still_and_something_was_left_out() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut moving = Moving::default();
        moving.came(1, false, at(0));
        assert_eq!((moving.next(), moving.still(at(9000))), (None, vec![]), "there is nothing more to see");
        // It moves, and another one beside it.
        for ms in [9000, 9040, 9080] {
            moving.came(1, true, at(ms));
        }
        moving.came(2, true, at(9100));
        assert_eq!((moving.next(), moving.still(at(9200))), (Some(at(9230)), vec![]));
        assert_eq!((moving.still(at(9230)), moving.still(at(9260)), moving.next()), (vec![1], vec![2], None));
        // What came after one that was not sure can be sure.
        moving.came(1, true, at(9300));
        moving.came(1, false, at(9400));
        assert_eq!(moving.still(at(9900)), [0; 0]);
    }
}
