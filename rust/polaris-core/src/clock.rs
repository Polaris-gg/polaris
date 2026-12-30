//! The time of day in words, with twelve hours twice or with all twenty-four, as the computer
//! has it or the settings say (`timestampFormat` in the Electron app).

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hours {
    /// As this computer shows them.
    #[default]
    #[serde(rename = "locale")]
    System,
    #[serde(rename = "12-hour")]
    Twelve,
    #[serde(rename = "24-hour")]
    TwentyFour,
}

/// The day has twenty-four hours in what is said from now on.
static ALL: AtomicBool = AtomicBool::new(false);

impl Hours {
    pub const EVERY: [Hours; 3] = [Hours::System, Hours::Twelve, Hours::TwentyFour];

    /// Every time that is said from now on is said this way.
    pub fn set(self) {
        static SYSTEM: OnceLock<bool> = OnceLock::new();
        let all = match self {
            Hours::System => *SYSTEM.get_or_init(crate::platform::shows_24_hours),
            Hours::Twelve => false,
            Hours::TwentyFour => true,
        };
        ALL.store(all, Relaxed);
    }
}

impl std::fmt::Display for Hours {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Hours::System => "System default",
            Hours::Twelve => "12-hour",
            Hours::TwentyFour => "24-hour",
        })
    }
}

/// "5:50 PM" or "17:50" for this second of a day (or of any later one).
pub fn time(second: u64) -> String {
    said(ALL.load(Relaxed), second)
}

/// "5 PM" or "17:00".
pub fn hour(hour: u64) -> String {
    let time = time(hour % 24 * 3600);
    time.strip_suffix(" AM").or(time.strip_suffix(" PM")).map_or(time.clone(), |twelve| format!("{}{}", twelve.trim_end_matches(":00"), &time[twelve.len()..]))
}

fn said(all: bool, second: u64) -> String {
    let (h, m) = (second / 3600 % 24, second / 60 % 60);
    if all { format!("{h:02}:{m:02}") } else { format!("{}:{m:02} {}", (h + 11) % 12 + 1, if h < 12 { "AM" } else { "PM" }) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_said_with_twelve_hours_or_all_of_them() {
        let at = |h: u64, m: u64| h * 3600 + m * 60 + 59;
        let both = |h, m| (said(false, at(h, m)), said(true, at(h, m)));
        for (h, m, twelve, all) in [(0, 0, "12:00 AM", "00:00"), (9, 5, "9:05 AM", "09:05"), (12, 5, "12:05 PM", "12:05"), (17, 50, "5:50 PM", "17:50"), (23, 59, "11:59 PM", "23:59")] {
            assert_eq!(both(h, m), (twelve.to_owned(), all.to_owned()));
        }
        assert_eq!(said(true, at(24 * 20_792 + 17, 50)), "17:50", "of any day");
        assert_eq!([0, 9, 12, 21].map(hour), ["12 AM", "9 AM", "12 PM", "9 PM"]);
        // What the computer has can be asked, whatever it is.
        crate::platform::shows_24_hours();
    }
}
