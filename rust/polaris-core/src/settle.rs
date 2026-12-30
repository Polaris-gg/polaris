//! Settling and snoozing, after `client-runtime/state/threadSettled.ts`.
//!
//! A thread sits in the inbox until it is *settled* (done: by hand, or after
//! some quiet days) or *snoozed* (hidden until a wake time). Anything new
//! happening in it brings it back.

use crate::calendar;
use crate::model::Thread;

const HOUR: u64 = 3600;
const DAY: u64 = 86_400;
const EVENING_HOUR: u64 = 18;
const MORNING_HOUR: u64 = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Active,
    Snoozed,
    Settled,
}

/// Where a thread belongs. `auto_days` is the quiet time after which it
/// settles by itself (0 = never), unless it is one that stays.
pub fn place(t: &Thread, now: u64, auto_days: u32, running: bool) -> Place {
    if t.archived.is_some() {
        return Place::Settled;
    }
    // A turn that finished after the snooze raises the thread's hand.
    let woken = t.snoozed_at.is_some_and(|at| t.updated_at > at);
    if t.snoozed_until.is_some_and(|until| until > now) && !woken {
        return Place::Snoozed;
    }
    if running {
        return Place::Active;
    }
    match t.settled {
        Some(true) => Place::Settled,
        Some(false) => Place::Active,
        None if auto_days > 0 && !t.stays && !t.messages.is_empty() && now.saturating_sub(stirred(t, now)) > u64::from(auto_days) * DAY => Place::Settled,
        None => Place::Active,
    }
}

/// Ends a thread's snooze. The user wants it back now: one that is old enough to be settled stays
/// in sight all the same.
pub fn wake(t: &mut Thread, now: u64, auto_days: u32) {
    (t.snoozed_at, t.snoozed_until) = (None, None);
    if place(t, now, auto_days, false) == Place::Settled {
        t.settled = Some(false);
    }
}

/// When something happened to the thread last. That it came back from a snooze counts, too: one put
/// off for a week would else be put away as an old one on the day it is wanted.
fn stirred(t: &Thread, now: u64) -> u64 {
    t.snoozed_until.filter(|until| *until <= now).map_or(t.updated_at, |until| until.max(t.updated_at))
}

/// Its snooze is over, and the user did nothing with it since: the thread stands where it stood
/// before, so its row has to say that it is back.
pub fn woke(t: &Thread, now: u64) -> bool {
    let over = t.snoozed_until.is_some_and(|until| until <= now);
    // One that came back by itself before that has other news.
    let news = t.snoozed_at.is_some_and(|at| t.updated_at > at);
    over && !news && t.settled != Some(true) && t.archived.is_none()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preset {
    pub label: &'static str,
    pub until: u64,
}

/// The "snooze until" choices. `offset` is local time minus UTC, in seconds.
pub fn presets(now: u64, offset: i64) -> Vec<Preset> {
    let local = now.saturating_add_signed(offset);
    let midnight = local - local % DAY;
    let utc = |l: u64| l.saturating_add_signed(-offset);
    let mut out = vec![Preset { label: "In 1 hour", until: now + HOUR }, Preset { label: "In 3 hours", until: now + 3 * HOUR }];
    let evening = midnight + EVENING_HOUR * HOUR;
    if evening > local + HOUR {
        out.push(Preset { label: "This evening", until: utc(evening) });
    }
    let tomorrow = midnight + DAY + MORNING_HOUR * HOUR;
    out.push(Preset { label: "Tomorrow", until: utc(tomorrow) });
    // 1970-01-01 was a Thursday; 0 = Sunday.
    let weekday = (local / DAY + 4) % 7;
    let to_monday = match (8 - weekday) % 7 {
        0 => 7,
        n => n,
    };
    let next_week = midnight + to_monday * DAY + MORNING_HOUR * HOUR;
    if next_week != tomorrow {
        out.push(Preset { label: "Next week", until: utc(next_week) });
    }
    out
}

/// The time that typed words mean, for a snooze that none of the [`presets`] is right for: a span
/// ("90m", "2 hours", "3d"), a time of day ("14:30", "9 pm"), a day ("tomorrow", "fri",
/// "2027-01-05"), or a day and a time. A day alone begins at nine in the morning, and a time that
/// is over today means tomorrow. `None`: the words say no time that is still to come.
pub fn until(words: &str, now: u64, offset: i64) -> Option<u64> {
    let words = words.to_lowercase();
    let words: Vec<&str> = words.split([' ', ',']).filter(|w| !matches!(*w, "" | "in" | "at" | "on" | "until" | "for")).collect();
    if let Some(secs) = span(&words) {
        return Some(now + secs);
    }
    let local = now.saturating_add_signed(offset);
    let midnight = local - local % DAY;
    let (mut day, mut clock) = (None, None);
    let mut rest = words.into_iter().peekable();
    while let Some(word) = rest.next() {
        let half = rest.next_if(|next| matches!(*next, "am" | "pm"));
        let found = if half.is_none() { day_of(word, midnight) } else { None };
        match found {
            Some(at) if day.is_none() => day = Some(at),
            None if clock.is_none() => clock = Some(clock_of(&format!("{word}{}", half.unwrap_or_default()))?),
            _ => return None,
        }
    }
    let at = match (day, clock) {
        (None, None) => return None,
        (Some(day), clock) => day + clock.unwrap_or(MORNING_HOUR * HOUR),
        (None, Some(clock)) if midnight + clock > local => midnight + clock,
        (None, Some(clock)) => midnight + DAY + clock,
    };
    Some(at.saturating_add_signed(-offset)).filter(|at| *at > now)
}

/// "2h", "2 h", "1.5 hours": in seconds.
fn span(words: &[&str]) -> Option<u64> {
    let whole = words.concat();
    let digits = whole.find(|c: char| !c.is_ascii_digit() && c != '.')?;
    let many: f64 = whole[..digits].parse().ok()?;
    let one = match &whole[digits..] {
        "m" | "min" | "mins" | "minute" | "minutes" => 60,
        "h" | "hr" | "hrs" | "hour" | "hours" => HOUR,
        "d" | "day" | "days" => DAY,
        "w" | "week" | "weeks" => 7 * DAY,
        _ => return None,
    };
    // Ten years are as good as never.
    let secs = many * one as f64;
    (secs >= 60.0 && secs <= 3650.0 * DAY as f64).then_some(secs as u64)
}

/// The midnight a day begins with: "today", "tomorrow", the next "friday" or "fri", "2027-01-05".
fn day_of(word: &str, midnight: u64) -> Option<u64> {
    const NAMES: [&str; 7] = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];
    match word {
        "today" => return Some(midnight),
        "tomorrow" => return Some(midnight + DAY),
        _ => {}
    }
    if word.len() >= 3
        && let Some(named) = NAMES.iter().position(|name| name.starts_with(word))
    {
        let today = (midnight / DAY + 4) % 7;
        let ahead = (named as u64 + 7 - today) % 7;
        return Some(midnight + if ahead == 0 { 7 } else { ahead } * DAY);
    }
    let parts: Vec<&str> = word.split('-').collect();
    let [year, month, day] = parts[..] else { return None };
    crate::calendar::day(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?).map(|day| day * DAY)
}

/// "14:30", "9:05pm", "9am": the seconds of the day before it.
fn clock_of(word: &str) -> Option<u64> {
    let (word, half) = match (word.strip_suffix("am"), word.strip_suffix("pm")) {
        (Some(w), _) => (w, Some(0)),
        (_, Some(w)) => (w, Some(12)),
        _ => (word, None),
    };
    let (h, m) = match word.split_once(':') {
        Some((h, m)) if m.len() == 2 => (h, m),
        None if half.is_some() => (word, "00"),
        _ => return None,
    };
    let (h, m): (u64, u64) = (h.parse().ok()?, m.parse().ok()?);
    let h = match half {
        Some(more) if (1..=12).contains(&h) => h % 12 + more,
        None if h < 24 => h,
        _ => return None,
    };
    (m < 60).then_some(h * HOUR + m * 60)
}

/// Local time minus UTC in seconds.
pub fn local_offset() -> i64 {
    crate::platform::local_offset()
}

#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn parse_offset(s: &str) -> Option<i64> {
    if s.len() != 5 {
        return None;
    }
    let sign = match &s[..1] {
        "+" => 1,
        "-" => -1,
        _ => return None,
    };
    let h: i64 = s[1..3].parse().ok()?;
    let m: i64 = s[3..].parse().ok()?;
    Some(sign * (h * 3600 + m * 60))
}

/// "9:00 AM", with the weekday when it is not today, and with the date when that would not be clear.
pub fn when_label(until: u64, now: u64, offset: i64) -> String {
    let (u, n) = (until.saturating_add_signed(offset), now.saturating_add_signed(offset));
    let (h, m) = (u % DAY / HOUR, u % HOUR / 60);
    let time = format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" });
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let (year, month, day) = calendar::civil(u / DAY);
    let date = format!("{} {day}", calendar::MONTHS[month as usize - 1]);
    match (u / DAY).saturating_sub(n / DAY) {
        _ if u / DAY == n / DAY => time,
        1..=6 => format!("{} {time}", DAYS[((u / DAY + 4) % 7) as usize]),
        ahead if ahead > 300 => format!("{date} {year}, {time}"),
        _ => format!("{date}, {time}"),
    }
}

/// Compact "wakes in" label: "5m", "3h", "2d". Rounds up, never "0m".
pub fn wake_label(until: u64, now: u64) -> String {
    let left = until.saturating_sub(now);
    match left {
        0 => "now".into(),
        s if s < HOUR => format!("{}m", s.div_ceil(60)),
        s if s < DAY => format!("{}h", s.div_ceil(HOUR)),
        s => format!("{}d", s.div_ceil(DAY)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Message, ProviderKind};

    fn thread(updated_at: u64) -> Thread {
        let mut t = Thread::new("t".into(), "p".into(), ProviderKind::Claude, "x".into(), updated_at);
        t.messages.push(Message::User { text: "hi".into(), attachments: vec![], at: None, steer: false });
        t
    }

    #[test]
    fn quiet_threads_settle_and_overrides_win() {
        let now = 100 * DAY;
        let mut t = thread(now - 4 * DAY);
        assert_eq!(place(&t, now, 3, false), Place::Settled);
        assert_eq!(place(&t, now, 0, false), Place::Active);
        assert_eq!(place(&t, now, 3, true), Place::Active);
        t.stays = true;
        assert_eq!(place(&t, now, 3, false), Place::Active, "it was told to stay");
        t.stays = false;
        t.settled = Some(false);
        assert_eq!(place(&t, now, 3, false), Place::Active);
        t.updated_at = now;
        t.settled = Some(true);
        assert_eq!(place(&t, now, 3, false), Place::Settled);
    }

    #[test]
    fn snooze_hides_until_it_wakes_or_something_happens() {
        let now = 100 * DAY;
        let mut t = thread(now - 10);
        (t.snoozed_at, t.snoozed_until) = (Some(now), Some(now + HOUR));
        assert_eq!(place(&t, now, 3, false), Place::Snoozed);
        assert_eq!(place(&t, now + HOUR, 3, false), Place::Active);
        t.updated_at = now + 5;
        assert_eq!(place(&t, now + 6, 3, false), Place::Active);
    }

    #[test]
    fn a_thread_that_is_back_from_its_snooze_says_so() {
        let now = 100 * DAY;
        let mut t = thread(now - 10);
        assert!(!woke(&t, now), "it was never away");
        (t.snoozed_at, t.snoozed_until) = (Some(now), Some(now + 7 * DAY));
        let then = now + 7 * DAY;
        assert!(!woke(&t, then - 1) && woke(&t, then));
        // Put off for longer than threads stay, it stays from the day it is back.
        assert_eq!((place(&t, then, 3, false), place(&t, then + 3 * DAY, 3, false), place(&t, then + 3 * DAY + 1, 3, false)), (Place::Active, Place::Active, Place::Settled));
        let is = |change: fn(&mut Thread)| {
            let mut t = t.clone();
            change(&mut t);
            woke(&t, then)
        };
        assert!(!is(|t| t.updated_at = t.snoozed_until.unwrap() + 5), "the user wrote to it");
        assert!(!is(|t| t.updated_at = t.snoozed_at.unwrap() + 5), "it came back before, with something to say");
        assert!(!is(|t| t.settled = Some(true)) && !is(|t| t.archived = Some(1)) && !is(Thread::revive));
        // Woken by hand it has no word to say, and it is not settled for its age.
        let day_10 = then + 3 * DAY;
        wake(&mut t, day_10, 3);
        assert_eq!((woke(&t, day_10), t.settled, place(&t, day_10, 3, false)), (false, Some(false), Place::Active));
        let mut young = thread(day_10);
        young.snoozed_until = Some(day_10 + HOUR);
        wake(&mut young, day_10, 3);
        assert_eq!((young.settled, young.snoozed_until), (None, None));
    }

    #[test]
    fn presets_follow_the_local_calendar() {
        // Day 3 of the epoch is a Sunday: "Next week" is "Tomorrow" and is left out.
        let sunday_noon = 3 * DAY + 12 * HOUR;
        let labels: Vec<_> = presets(sunday_noon, 0).iter().map(|p| p.label).collect();
        assert_eq!(labels, ["In 1 hour", "In 3 hours", "This evening", "Tomorrow"]);
        let monday_night = 4 * DAY + 20 * HOUR;
        let p = presets(monday_night - 7200, 7200);
        assert_eq!(p.last().unwrap().until, 11 * DAY + 9 * HOUR - 7200);
        assert_eq!(parse_offset("-0330"), Some(-12_600));
        assert_eq!(wake_label(61, 0), "2m");
    }

    #[test]
    fn a_time_is_told_with_as_much_of_its_day_as_it_takes() {
        // Saturday, 10 January 1970, noon.
        let noon = 9 * DAY + 12 * HOUR;
        let at = |until| when_label(until, noon, 0);
        assert_eq!(at(noon + HOUR), "1:00 PM");
        assert_eq!(at(10 * DAY + 9 * HOUR), "Sun 9:00 AM");
        assert_eq!(at(15 * DAY), "Fri 12:00 AM");
        assert_eq!(at(16 * DAY + 9 * HOUR), "Jan 17, 9:00 AM", "Saturday could be today");
        assert_eq!(at(375 * DAY), "Jan 11 1971, 12:00 AM");
    }

    #[test]
    fn typed_words_mean_a_time() {
        // Saturday, 10 January 1970, 12:00 two hours east of Greenwich.
        let (offset, noon) = (7200, 9 * DAY + 12 * HOUR);
        let at = |words: &str| until(words, noon - 7200, offset).map(|t| t + 7200);
        for (words, wanted) in [
            ("90m", noon + 90 * 60),
            ("in 2 hours", noon + 2 * HOUR),
            ("1.5h", noon + 90 * 60),
            ("3 days", noon + 3 * DAY),
            ("1w", noon + 7 * DAY),
            ("14:30", 9 * DAY + 14 * HOUR + 1800),
            ("9:00", 10 * DAY + 9 * HOUR),
            ("9 pm", 9 * DAY + 21 * HOUR),
            ("12am", 10 * DAY),
            ("tomorrow", 10 * DAY + 9 * HOUR),
            ("tomorrow at 7:15 pm", 10 * DAY + 19 * HOUR + 900),
            ("mon", 11 * DAY + 9 * HOUR),
            ("Saturday 14:00", 16 * DAY + 14 * HOUR),
            ("14:00, fri", 15 * DAY + 14 * HOUR),
            ("1970-03-01 8am", 59 * DAY + 8 * HOUR),
            ("2024-02-29", 19_782 * DAY + 9 * HOUR),
        ] {
            assert_eq!(at(words), Some(wanted), "{words}");
        }
        for words in ["", "soon", "9", "0m", "25:00", "14:3", "13pm", "0am", "today 9:00", "1970-01-05", "2023-02-29", "1970-13-01", "fri sat", "9:00 10:00", "pm", "99999999d", "-3h"] {
            assert_eq!(at(words), None, "{words}");
        }
    }
}
