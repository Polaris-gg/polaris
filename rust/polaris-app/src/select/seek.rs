//! The way to words that are quoted elsewhere: they come into sight and light up.

use super::*;

/// How long the list may take to show a reply before the way to its quote is given up.
pub(super) const PATIENCE: Duration = Duration::from_millis(1500);

/// The mark on a quote that was gone to (`AssistantCitationSource.tsx`): two pulses of this many
/// seconds, the second of which stays at its height, then it fades.
pub(super) const PULSE: f32 = 0.65;

pub(super) const HOLD: f32 = 1.575;

pub(super) const FADE: f32 = 0.45;

pub(super) const PEAK: f32 = 0.45;

/// A quote gone to stands this far below the list's top, or a third of the way down in a low one.
pub(super) const BELOW_TOP: f32 = 120.0;

/// What the mark on a quote is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Stage {
    /// On the way there since then, and whether the list was told where to.
    Going(Instant, bool),
    /// In sight since then: it pulses, and goes by itself.
    There(Instant),
    /// It stays until [`unmark`].
    Held,
}

/// A quote that is marked in the reply it was taken from.
pub(super) struct Spot {
    pub(super) key: u64,
    /// The reply ([`Rich::source`]).
    pub(super) source: u64,
    pub(super) quote: String,
    pub(super) stage: Stage,
    /// Motion is not wanted: no pulses.
    pub(super) still: bool,
    /// The reply's texts are asked for their words and places.
    pub(super) asking: bool,
    pub(super) heard: Vec<Heard>,
    /// The marked bytes of the text at each place in the list.
    pub(super) found: Vec<(Rectangle, usize, usize)>,
}

pub(super) struct Heard {
    pub(super) bounds: Rectangle,
    pub(super) text: String,
    /// What is copied for each of its chips, and what is seen of it.
    pub(super) chips: Vec<(String, String)>,
    /// Where its marked words begin, if it has any.
    pub(super) top: Option<f32>,
}

pub(super) fn spot(key: u64, source: u64, quote: &str, stage: Stage, still: bool) {
    let new = Spot { key, source, quote: quote.to_owned(), stage, still, asking: false, heard: vec![], found: vec![] };
    SPOT.with(|s| *s.borrow_mut() = Some(new));
}

/// Brings the quote in the reply `source` of the list `key` in sight and marks it for a moment.
pub fn go_to(key: u64, source: u64, quote: &str, still: bool) {
    spot(key, source, quote, Stage::Going(Instant::now(), false), still);
}

/// Marks a quote where it stands, until [`unmark`].
pub fn hold(key: u64, source: u64, quote: &str) {
    spot(key, source, quote, Stage::Held, true);
}

pub fn unmark() {
    SPOT.with(|s| *s.borrow_mut() = None);
}

/// These lists are on screen now: a mark or a selection in another one goes. The way to a quote in
/// one of these goes on.
pub fn shown(keys: &[u64]) {
    SPOT.with(|s| drop(s.borrow_mut().take_if(|spot| !keys.contains(&spot.key))));
    if SEL.with(|s| !keys.contains(&s.borrow().key)) {
        clear();
    }
}

/// How strong the mark on a quote is after `secs`; `None` once it is over.
pub(super) fn strength(secs: f32, still: bool) -> Option<f32> {
    let all = 1.5 * PULSE + HOLD + FADE;
    if secs >= all {
        return None;
    }
    // The whole of it runs on one curve, the pulses too.
    let at = crate::anim::ease_in_out_css(secs / all) * all;
    let pulse = |s: f32| if still { PEAK } else { PEAK * (1.0 - (s / PULSE * 2.0 - 1.0).abs()) };
    Some(match at {
        s if s < 1.5 * PULSE => pulse(s % PULSE),
        s if s < all - FADE => PEAK,
        s => PEAK * (all - s) / FADE,
    })
}

/// The bytes that a quote covers in each of a reply's texts, which come in the order they are
/// read in. A selection has their letters exactly; a quote of the reply's Markdown only what is
/// seen of it ([`polaris_core::context::bare`]).
pub(super) fn covered(texts: &[&str], quote: &str) -> Vec<Option<(usize, usize)>> {
    // The room for a link's picture ends in a character that nobody sees.
    let seen = |c: char| !c.is_whitespace() && c != crate::named::JOIN;
    let exact: String = quote.chars().filter(|c| seen(*c)).collect();
    let ends = find(texts, &exact, seen).or_else(|| find(texts, &polaris_core::context::bare(quote), char::is_alphanumeric));
    let Some(((first, from), (last, to))) = ends else { return vec![None; texts.len()] };
    // With a chip's letters goes the room around them.
    let edge = ['\u{a0}', crate::named::JOIN];
    let from = texts[first][..from].trim_end_matches(edge).len();
    let to = texts[last].len() - texts[last][to..].trim_start_matches(edge).len();
    let part = |k: usize, text: &str| ((first..=last).contains(&k)).then_some((if k == first { from } else { 0 }, if k == last { to } else { text.len() })).filter(|(a, b)| a < b);
    texts.iter().enumerate().map(|(k, text)| part(k, text)).collect()
}

/// Where `needle` begins and ends in the texts when only the characters that `counts` counts are
/// compared: the text and the byte in it. Whole words go before a part of a longer one.
pub(super) fn find(texts: &[&str], needle: &str, counts: fn(char) -> bool) -> Option<((usize, usize), (usize, usize))> {
    if needle.is_empty() {
        return None;
    }
    let mut hay = String::new();
    // For each character that counts: where it is in `hay`, its text, and its bytes there.
    let mut at: Vec<(usize, usize, usize, usize)> = vec![];
    for (k, text) in texts.iter().enumerate() {
        for (i, c) in text.char_indices().filter(|(_, c)| counts(*c)) {
            at.push((hay.len(), k, i, i + c.len_utf8()));
            hay.push(c);
        }
    }
    let place = |start: usize| {
        let first = at.partition_point(|(h, ..)| *h < start);
        let last = at.partition_point(|(h, ..)| *h < start + needle.len()) - 1;
        ((at[first].1, at[first].2), (at[last].1, at[last].3))
    };
    let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let whole = |&((k, from), (l, to)): &((usize, usize), (usize, usize))| {
        let (before, after) = (texts[k][..from].chars().next_back(), texts[l][to..].chars().next());
        !(letter(before) && letter(needle.chars().next()) || letter(after) && letter(needle.chars().next_back()))
    };
    let mut all = hay.match_indices(needle).map(|(start, _)| place(start));
    let one = all.next()?;
    Some(if whole(&one) { one } else { all.find(whole).unwrap_or(one) })
}

/// A quote as its reply shows it: what is copied for a chip is not what is seen of it.
pub(super) fn as_shown<'a>(quote: &str, chips: impl Iterator<Item = &'a (String, String)>) -> String {
    let mut chips: Vec<_> = chips.collect();
    // The longest first, as one may be the beginning of another.
    chips.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
    chips.dedup();
    chips.into_iter().fold(quote.to_owned(), |quote, (copy, seen)| quote.replace(copy, seen))
}

impl Spot {
    /// The reply's texts have answered: finds the quote in them and brings it in sight. `false`
    /// once the mark is over. The list has to be drawn again unless the mark is held and stands
    /// where it did.
    pub(super) fn step(&mut self, track: Track, go: impl FnOnce(f32)) -> (bool, bool) {
        self.asking = false;
        let heard = std::mem::take(&mut self.heard);
        let texts: Vec<&str> = heard.iter().map(|h| h.text.as_str()).collect();
        let quote = as_shown(&self.quote, heard.iter().flat_map(|h| &h.chips));
        let found: Vec<_> = covered(&texts, &quote).into_iter().zip(&heard).filter_map(|(part, h)| part.map(|(a, b)| (h.bounds, a, b))).collect();
        let moved = found != self.found;
        self.found = found;
        match self.stage {
            Stage::Held => (true, moved),
            Stage::There(since) => (strength(since.elapsed().as_secs_f32(), self.still).is_some(), true),
            Stage::Going(since, told) => {
                // Its first line; or where the reply begins, when none of it is found there.
                let top = match self.found.is_empty() {
                    true => heard.first().map(|h| h.bounds.y),
                    false => heard.iter().filter_map(|h| h.top).reduce(f32::min).filter(|_| !moved),
                };
                match top {
                    Some(top) if !told && track.key == self.key => {
                        go(top - track.top - BELOW_TOP.min(track.view / 3.0));
                        // However long it took to show the list, it has its time to get there.
                        self.stage = Stage::Going(Instant::now(), true);
                        return (true, true);
                    }
                    Some(_) if told && (track.offset - track.to).abs() < 1.0 => {
                        self.stage = Stage::There(Instant::now());
                        return (!self.found.is_empty(), true);
                    }
                    _ => {}
                }
                // A long thread may take its time to be drawn first: found is soon gone to.
                let patience = if told || self.found.is_empty() { PATIENCE } else { 4 * PATIENCE };
                (since.elapsed() < patience, true)
            }
        }
    }
}
