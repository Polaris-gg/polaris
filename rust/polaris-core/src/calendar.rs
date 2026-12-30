//! Days counted from the unix epoch, and their dates (Howard Hinnant's algorithms for them).

pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// The year, the month (1 to 12) and the day of the month.
pub fn civil(day: u64) -> (i64, u32, u32) {
    let z = day as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m as u32, d as u32)
}

/// The day with this date. `None`: the calendar has no such day, or it is not in our time.
pub fn day(year: i64, month: i64, day: i64) -> Option<u64> {
    if !(1970..10_000).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (y, m) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let days = u64::try_from(era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468).ok()?;
    // "30 February" would be a day in March.
    (civil(days).2 == day as u32).then_some(days)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_dates_go_both_ways() {
        assert_eq!((civil(0), civil(20_792), civil(11_016)), ((1970, 1, 1), (2026, 12, 5), (2000, 2, 29)));
        for days in [0, 58, 59, 11_016, 20_792, 47_540, 2_000_000] {
            let (y, m, d) = civil(days);
            assert_eq!(day(y, m.into(), d.into()), Some(days));
        }
        for (y, m, d) in [(2023, 2, 29), (2100, 2, 29), (2026, 4, 31), (2026, 13, 1), (2026, 0, 1), (2026, 1, 0), (1969, 12, 31), (12_000, 1, 1)] {
            assert_eq!(day(y, m, d), None, "{y}-{m}-{d}");
        }
    }
}
