//! Writes a time as a text.

use std::time::{SystemTime, UNIX_EPOCH};

const DAY: u64 = 86_400;

/// Nanoseconds since 1970.
pub(super) fn nanos(time: SystemTime) -> i64 {
    let nanos = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    i64::try_from(nanos).unwrap_or(i64::MAX)
}

/// `2026-10-16T01:00:00.0000000+00:00`. All texts have the same length, so their order is the order of the times.
pub(super) fn text_of_time(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let (days, seconds) = (since.as_secs() / DAY, since.as_secs() % DAY);
    let (year, month, day) = date(days);
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let part = since.subsec_nanos() / 100;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{part:07}+00:00")
}

/// The date of a number of days since 1970. Years start in March here, so that the leap day is the last day of a year.
fn date(days: u64) -> (u64, u64, u64) {
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day_of_year = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    (year + era * 400 + next, month, day)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn writes_leap_days_and_the_end_of_a_century() {
        let text = |seconds| text_of_time(UNIX_EPOCH + Duration::from_secs(seconds));
        assert_eq!(text(0), "1970-01-01T00:00:00.0000000+00:00");
        assert_eq!(text(951_782_400), "2000-02-29T00:00:00.0000000+00:00");
        assert_eq!(text(4_107_542_399), "2100-02-28T23:59:59.0000000+00:00");
        assert_eq!(text(4_107_542_400), "2100-03-01T00:00:00.0000000+00:00");
    }
}
