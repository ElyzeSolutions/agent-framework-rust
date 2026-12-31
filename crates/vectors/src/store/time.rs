//! Dates and times as numbers, for a store whose driver does not take them as texts.
//!
//! The JSON form of a date is `2026-10-16`, and the one of a time is as in RFC 3339.

use crate::scalar::time::{parse_date, parse_date_time};

const DAY: i64 = 86_400_000_000;

/// The days since 1970-01-01. `None`: the text is not a date.
///
/// ```
/// use agent_framework_vectors::store::time::{read_date, write_date};
///
/// assert_eq!(read_date("2000-02-29"), Some(11_016));
/// assert_eq!(write_date(11_016).as_deref(), Some("2000-02-29"));
/// assert_eq!(read_date("2001-02-29"), None);
/// ```
#[must_use]
pub fn read_date(text: &str) -> Option<i32> {
    i32::try_from(parse_date(text)?).ok()
}

/// The microseconds since 1970 in UTC. More digits of a second are cut.
///
/// `None`: the text is not a time, or it has no zone, so nobody knows which time it is.
///
/// ```
/// use agent_framework_vectors::store::time::{read_date_time, write_date_time};
///
/// let micros = read_date_time("1970-01-01T02:00:00.5+01:00");
/// assert_eq!(micros, Some(3_600_500_000));
/// assert_eq!(write_date_time(3_600_500_000).as_deref(), Some("1970-01-01T01:00:00.500000Z"));
/// assert_eq!(read_date_time("1970-01-01T02:00:00"), None);
/// ```
#[must_use]
pub fn read_date_time(text: &str) -> Option<i64> {
    i64::try_from(parse_date_time(text)?.utc_nanos()?.div_euclid(1000)).ok()
}

/// The date of a number of days since 1970-01-01. `None`: the year does not have four digits.
#[must_use]
pub fn write_date(days: i32) -> Option<String> {
    // Years start in March here, so that the leap day is the last day of a year.
    let days = i64::from(days) + 719_468;
    let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day_of_year = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    let year = year + era * 400 + next;
    (0..=9999)
        .contains(&year)
        .then(|| format!("{year:04}-{month:02}-{day:02}"))
}

/// The time of a number of microseconds since 1970, in UTC. `None`: the year does not have four digits.
#[must_use]
pub fn write_date_time(micros: i64) -> Option<String> {
    let date = write_date(i32::try_from(micros.div_euclid(DAY)).ok()?)?;
    let rest = micros.rem_euclid(DAY);
    let (seconds, part) = (rest / 1_000_000, rest % 1_000_000);
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let part = if part == 0 {
        String::new()
    } else {
        format!(".{part:06}")
    };
    Some(format!("{date}T{hour:02}:{minute:02}:{second:02}{part}Z"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_comes_back_as_it_was() {
        for text in [
            "0000-01-01",
            "0001-01-01",
            "1600-02-29",
            "1969-12-31",
            "1970-01-01",
            "2100-02-28",
            "2100-03-01",
            "9999-12-31",
        ] {
            let days = read_date(text).unwrap();
            assert_eq!(write_date(days).as_deref(), Some(text));
        }
        assert_eq!(write_date(read_date("9999-12-31").unwrap() + 1), None);
        assert_eq!(write_date(read_date("0000-01-01").unwrap() - 1), None);
        assert_eq!((write_date(i32::MAX), write_date(i32::MIN)), (None, None));
    }

    #[test]
    fn a_time_comes_back_in_utc() {
        for (text, expected) in [
            ("2026-03-02T11:00:00+01:00", "2026-03-02T10:00:00Z"),
            ("1969-12-31T23:59:59.25Z", "1969-12-31T23:59:59.250000Z"),
            (
                "2026-03-02T10:00:00.123456789Z",
                "2026-03-02T10:00:00.123456Z",
            ),
            ("9999-12-31T23:59:59Z", "9999-12-31T23:59:59Z"),
        ] {
            let micros = read_date_time(text).unwrap();
            assert_eq!(write_date_time(micros).as_deref(), Some(expected));
        }
        assert_eq!(write_date_time(i64::MAX), None);
        assert_eq!(write_date_time(i64::MIN), None);
        assert_eq!(read_date_time("2026-03-02"), None);
    }
}
