//! Threads pinned to the top of the sidebar, in the order the user gave them
//! (`sortPinnedThreadsForSidebar` in the Electron app).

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

    /// Threads that are gone need no pins.
    pub(crate) fn drop_lost_pins(&mut self) {
        let threads = &self.threads;
        self.pins.retain(|pin| threads.iter().any(|t| t.id == *pin));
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
}
