//! Where you have been in the window, for the back and forward arrows.

/// Places in the order they were opened, and which one is showing.
#[derive(Debug)]
pub struct Nav<P> {
    seen: Vec<P>,
    at: usize,
}

/// How many places are remembered.
const KEPT: usize = 100;

impl<P> Default for Nav<P> {
    fn default() -> Self {
        Self { seen: Vec::new(), at: 0 }
    }
}

impl<P: PartialEq + Clone> Nav<P> {
    pub fn current(&self) -> Option<&P> {
        self.seen.get(self.at)
    }

    /// Notes a place that was just opened. Going somewhere new forgets where "forward" led.
    pub fn visit(&mut self, place: P) {
        if self.current() == Some(&place) {
            return;
        }
        self.seen.truncate(self.at + 1);
        self.seen.push(place);
        if self.seen.len() > KEPT {
            self.seen.remove(0);
        }
        self.at = self.seen.len() - 1;
    }

    /// The same place shows something else now: no step to go back.
    pub fn turn(&mut self, place: P) {
        if let Some(now) = self.seen.get_mut(self.at) {
            *now = place;
        }
        if self.at > 0 && self.seen[self.at - 1] == self.seen[self.at] {
            self.seen.remove(self.at);
            self.at -= 1;
        }
    }

    pub fn can_back(&self) -> bool {
        self.at > 0
    }

    pub fn can_forward(&self) -> bool {
        self.at + 1 < self.seen.len()
    }

    /// The places before this one, nearest first.
    pub fn behind(&self) -> impl Iterator<Item = &P> {
        self.seen[..self.at.min(self.seen.len())].iter().rev()
    }

    /// The places this one was left for, nearest first.
    pub fn ahead(&self) -> impl Iterator<Item = &P> {
        self.seen.iter().skip(self.at + 1)
    }

    /// Steps to the place before this one.
    pub fn back(&mut self) -> Option<P> {
        if !self.can_back() {
            return None;
        }
        self.at -= 1;
        self.current().cloned()
    }

    /// Steps to the place this one was left for.
    pub fn forward(&mut self) -> Option<P> {
        if !self.can_forward() {
            return None;
        }
        self.at += 1;
        self.current().cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_and_forward_walk_the_places_in_order() {
        let mut nav = Nav::default();
        assert!(!nav.can_back() && !nav.can_forward());
        for place in ["home", "thread", "usage"] {
            nav.visit(place);
        }
        assert_eq!((nav.back(), nav.back(), nav.back()), (Some("thread"), Some("home"), None));
        assert_eq!(nav.forward(), Some("thread"));
        assert!(nav.can_back() && nav.can_forward());
    }

    #[test]
    fn a_new_place_forgets_what_was_ahead() {
        let mut nav = Nav::default();
        for place in ["home", "thread", "usage"] {
            nav.visit(place);
        }
        nav.back();
        nav.back();
        nav.visit("settings");
        assert_eq!(nav.forward(), None);
        assert_eq!((nav.back(), nav.back()), (Some("home"), None));
    }

    #[test]
    fn staying_put_adds_nothing() {
        let mut nav = Nav::default();
        nav.visit("home");
        nav.visit("home");
        assert!(!nav.can_back());
    }

    #[test]
    fn a_place_can_turn_into_another() {
        let mut nav = Nav::default();
        nav.visit("home");
        nav.visit("left");
        nav.turn("right");
        assert_eq!((nav.current().copied(), nav.back()), (Some("right"), Some("home")));
        // Where the one before it is the same place, they are one.
        for place in ["left", "right"] {
            nav.visit(place);
        }
        nav.turn("left");
        assert_eq!((nav.current().copied(), nav.back()), (Some("left"), Some("home")));
    }

    #[test]
    fn both_ways_are_listed_nearest_first() {
        let mut nav = Nav::default();
        assert_eq!((nav.behind().count(), nav.ahead().count()), (0, 0));
        for place in ["home", "thread", "usage", "settings"] {
            nav.visit(place);
        }
        nav.back();
        assert_eq!(nav.behind().copied().collect::<Vec<_>>(), ["thread", "home"]);
        assert_eq!(nav.ahead().copied().collect::<Vec<_>>(), ["settings"]);
    }

    #[test]
    fn only_the_latest_places_are_kept() {
        let mut nav = Nav::default();
        for n in 0..KEPT + 20 {
            nav.visit(n);
        }
        let mut steps = 0;
        while nav.back().is_some() {
            steps += 1;
        }
        assert_eq!(steps, KEPT - 1);
        assert_eq!(nav.current(), Some(&20));
    }
}
