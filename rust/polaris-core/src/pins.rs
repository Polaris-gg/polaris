//! Threads pinned to the top of the sidebar, in the order the user gave them
//! (`sortPinnedThreadsForSidebar` in the Electron app), and the places of the active ones
//! (`sortActiveThreadsByOrderKey`): what is new comes first, and below it what the user arranged
//! stays as it is, whatever happens in it.

use crate::model::State;

impl State {
    pub fn is_pinned(&self, id: &str) -> bool {
        self.pins.iter().any(|pin| pin == id)
    }

    /// Pins a thread as number `at` of them, from 0, or moves it there.
    pub fn pin(&mut self, id: &str, at: usize) {
        self.unpin(id);
        self.pins.insert(at.min(self.pins.len()), id.to_owned());
    }

    /// The same in front of another pinned one, or with `None` after the last of them.
    pub fn pin_before(&mut self, id: &str, next: Option<&str>) {
        if next == Some(id) {
            return;
        }
        self.unpin(id);
        let at = next.and_then(|next| self.pins.iter().position(|pin| pin == next));
        self.pin(id, at.unwrap_or(self.pins.len()));
    }

    /// Takes a thread's pin off, and tells which number it had.
    pub fn unpin(&mut self, id: &str) -> Option<usize> {
        let at = self.pins.iter().position(|pin| pin == id)?;
        self.pins.remove(at);
        Some(at)
    }

    /// Threads that are gone need no pins, and no places.
    pub(crate) fn drop_lost_pins(&mut self) {
        let threads = &self.threads;
        for list in [&mut self.pins, &mut self.placed] {
            list.retain(|id| threads.iter().any(|t| t.id == *id));
        }
    }

    /// Which place a thread has among the active ones that have one, from 1. 0: it goes by time.
    pub fn place_of(&self, id: &str) -> usize {
        self.placed.iter().position(|placed| placed == id).map_or(0, |at| at + 1)
    }

    /// Puts an active thread in front of `next`, or with `None` after the last. `rows`: the active
    /// ones as they are listed. All below the first one with a place have one from now on.
    pub fn arrange(&mut self, rows: &[String], id: &str, next: Option<&str>) {
        let mut rows: Vec<String> = rows.iter().filter(|row| *row != id).cloned().collect();
        let at = next.and_then(|next| rows.iter().position(|row| row == next)).unwrap_or(rows.len());
        rows.insert(at, id.to_owned());
        let first = rows.iter().position(|row| row == id || self.place_of(row) > 0).unwrap_or(at);
        self.placed = rows.split_off(first);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ProviderKind, Thread};

    #[test]
    fn pins_keep_the_order_the_user_gave_them() {
        let mut state: State = serde_json::from_str("{}").unwrap();
        for id in ["a", "b", "c"] {
            state.threads.push(Thread::new(id.into(), "p".into(), ProviderKind::Claude, id.into(), 0));
            state.pin(id, 0);
        }
        assert_eq!(state.pins, ["c", "b", "a"], "a new pin goes on top");
        // One that is pinned moves.
        state.pin("c", 1);
        assert_eq!(state.pins, ["b", "c", "a"]);
        state.pin("b", 9);
        assert_eq!(state.pins, ["c", "a", "b"]);
        assert_eq!((state.unpin("a"), state.unpin("a")), (Some(1), None));
        assert!(state.is_pinned("c") && !state.is_pinned("a"));
        // Back where it was.
        state.pin("a", 1);
        assert_eq!(state.pins, ["c", "a", "b"]);

        // In front of another one, wherever it was itself.
        state.pin_before("b", Some("a"));
        assert_eq!(state.pins, ["c", "b", "a"]);
        state.pin_before("c", Some("a"));
        assert_eq!(state.pins, ["b", "c", "a"]);
        state.pin_before("c", Some("c"));
        assert_eq!(state.pins, ["b", "c", "a"], "in front of itself it stays");
        state.pin_before("b", None);
        assert_eq!(state.pins, ["c", "a", "b"]);

        state.threads.retain(|t| t.id != "a");
        state.drop_lost_pins();
        assert_eq!(state.pins, ["c", "b"]);
        // Older builds have no such field, and none is written without a pin.
        state.pins.clear();
        assert!(serde_json::to_value(&state).unwrap().get("pins").is_none());
    }

    #[test]
    fn what_was_arranged_stays_below_what_is_new() {
        let mut state = State::default();
        let rows = |state: &State, by_time: &str| {
            let mut rows: Vec<String> = by_time.split(' ').map(str::to_owned).collect();
            rows.sort_by_key(|id| state.place_of(id));
            rows
        };
        let moves = |state: &mut State, by_time: &str, id: &str, next: Option<&str>| {
            state.arrange(&rows(state, by_time), id, next);
            rows(state, by_time).join(" ")
        };
        // Those above it still go by time.
        assert_eq!(moves(&mut state, "a b c d e", "a", Some("d")), "b c a d e");
        assert_eq!(rows(&state, "c new b e d a").join(" "), "c new b a d e", "whatever happens in them");
        assert_eq!(moves(&mut state, "c new b e d a", "e", Some("a")), "c new b e a d");
        assert_eq!(moves(&mut state, "c new b e d a", "d", Some("new")), "c d new b e a");
        assert_eq!(moves(&mut state, "c new b e d a", "c", None), "d new b e a c");
        assert_eq!(state.placed.join(" "), "d new b e a c");
        // A state without any is saved as before.
        assert!(!serde_json::to_string(&State::default()).unwrap().contains("placed"));
    }
}
