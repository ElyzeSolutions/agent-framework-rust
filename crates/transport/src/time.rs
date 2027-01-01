//! Writes a time in the forms that services want, and reads the one of HTTP. These few forms are not worth a dependency.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DAY: u64 = 86_400;
const WEEK: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A Unix time as the framework writes the time of an answer: `2001-09-09T01:46:40.000000Z`. A time outside of the years 1 to 9999 is
/// none.
///
/// ```
/// # use agent_framework_transport::utc;
/// assert_eq!(utc(1e9).as_deref(), Some("2001-09-09T01:46:40.000000Z"));
/// assert_eq!(utc(f64::INFINITY), None);
/// assert_eq!(utc(f64::NAN), None);
/// ```
#[must_use]
pub fn utc(seconds: f64) -> Option<String> {
    // A cast makes a zero of it, and that is a time.
    if seconds.is_nan() {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a time outside of the range becomes the nearest one, and the check below refuses it"
    )]
    let micros = (seconds * 1e6).round() as i64;
    let (seconds, micros) = (micros.div_euclid(1_000_000), micros.rem_euclid(1_000_000));
    let (days, time) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = date(days);
    if !(1..=9999).contains(&year) {
        return None;
    }
    let (hour, minute, second) = (time / 3_600, time / 60 % 60, time % 60);
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{micros:06}Z"
    ))
}

/// Nanoseconds since 1970. A time before counts as 1970, here and in the functions below.
#[must_use]
pub fn unix_nanos(time: SystemTime) -> i64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_nanos()).unwrap_or(i64::MAX)
}

/// `1970-01-01T00:00:00.000000+00:00`, with so many digits of the second, at most 9. Python writes 6 and .NET writes 7. With 0 digits
/// there is no point.
///
/// All texts of one length are in the order of their times.
#[must_use]
pub fn iso_time(time: SystemTime, digits: usize) -> String {
    let at = Parts::of(time);
    let part = format!(".{:09}", at.nanos);
    let length = if digits == 0 { 0 } else { digits.min(9) + 1 };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{part:.length$}+00:00",
        at.year, at.month, at.day, at.hour, at.minute, at.second,
    )
}

/// `19700101T000000Z`, the short form of ISO 8601. The first eight letters are the day.
#[must_use]
pub fn short_time(time: SystemTime) -> String {
    let at = Parts::of(time);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        at.year, at.month, at.day, at.hour, at.minute, at.second
    )
}

/// `Thu, 01 Jan 1970 00:00:00 GMT`, as in the header `Date`.
#[must_use]
pub fn http_date(time: SystemTime) -> String {
    let at = Parts::of(time);
    let name = |names: &[&'static str], place: i64| {
        let place = usize::try_from(place).unwrap_or_default();
        names.get(place).copied().unwrap_or_default()
    };
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        name(&WEEK, at.days % 7),
        at.day,
        name(&MONTHS, at.month - 1),
        at.year,
        at.hour,
        at.minute,
        at.second
    )
}

/// Reads the form of [`http_date`]. `None`: it is another text, or a time before 1970.
#[must_use]
pub fn parse_http_date(text: &str) -> Option<SystemTime> {
    let mut parts = text.split_ascii_whitespace();
    let name = parts.next()?.strip_suffix(',')?;
    let day = number(parts.next()?, 2, 1, 31)?;
    let month = parts.next()?;
    let month = MONTHS.iter().position(|name| *name == month)?;
    let month = i64::try_from(month).ok()? + 1;
    let year = number(parts.next()?, 4, 1970, 9999)?;
    let mut clock = parts.next()?.split(':');
    let hour = number(clock.next()?, 2, 0, 23)?;
    let minute = number(clock.next()?, 2, 0, 59)?;
    // The last second of a day can be a leap second.
    let second = number(clock.next()?, 2, 0, 60)?;
    let is_end = clock.next().is_none() && parts.next() == Some("GMT") && parts.next().is_none();
    let days = days_until(year, month, day);
    // This also finds the 31st of a short month.
    let is_real = WEEK.contains(&name) && date(days) == (year, month, day);
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    let since = Duration::from_secs(u64::try_from(seconds).ok()?);
    (is_end && is_real)
        .then(|| UNIX_EPOCH.checked_add(since))
        .flatten()
}

fn number(text: &str, length: usize, from: i64, to: i64) -> Option<i64> {
    let is_good = text.len() == length && text.bytes().all(|digit| digit.is_ascii_digit());
    let number = is_good.then(|| text.parse().ok()).flatten()?;
    (from..=to).contains(&number).then_some(number)
}

struct Parts {
    days: i64,
    year: i64,
    month: i64,
    day: i64,
    hour: u64,
    minute: u64,
    second: u64,
    nanos: u32,
}

impl Parts {
    fn of(time: SystemTime) -> Self {
        let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
        let (days, rest) = (since.as_secs() / DAY, since.as_secs() % DAY);
        let days = i64::try_from(days).unwrap_or_default();
        let (year, month, day) = date(days);
        Self {
            days,
            year,
            month,
            day,
            hour: rest / 3_600,
            minute: rest / 60 % 60,
            second: rest % 60,
            nanos: since.subsec_nanos(),
        }
    }
}

/// The year, the month and the day after so many days since 1970, with the calendar of Howard Hinnant's `civil_from_days`.
///
/// Years start in March there, so the leap day is the last day of a year.
fn date(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let (era, day_of_era) = (shifted.div_euclid(146_097), shifted.rem_euclid(146_097));
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = (shifted_month + 2) % 12 + 1;
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

/// The other way around.
fn days_until(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let shifted_month = (month + 9) % 12;
    let leap_days = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    year * 365 + leap_days + (shifted_month * 153 + 2) / 5 + day - 1 - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    /// The edges of a month, a leap year and a century.
    #[test]
    fn writes_each_form() {
        for (seconds, http, short) in [
            (0, "Thu, 01 Jan 1970 00:00:00 GMT", "19700101T000000Z"),
            (
                951_782_399,
                "Mon, 28 Feb 2000 23:59:59 GMT",
                "20000228T235959Z",
            ),
            (
                951_782_400,
                "Tue, 29 Feb 2000 00:00:00 GMT",
                "20000229T000000Z",
            ),
            (
                1_440_938_160,
                "Sun, 30 Aug 2015 12:36:00 GMT",
                "20150830T123600Z",
            ),
            (
                1_798_675_323,
                "Thu, 31 Dec 2026 00:02:03 GMT",
                "20261231T000203Z",
            ),
            (
                1_798_761_599,
                "Thu, 31 Dec 2026 23:59:59 GMT",
                "20261231T235959Z",
            ),
            (
                4_107_542_399,
                "Sun, 28 Feb 2100 23:59:59 GMT",
                "21000228T235959Z",
            ),
            (
                4_107_542_400,
                "Mon, 01 Mar 2100 00:00:00 GMT",
                "21000301T000000Z",
            ),
        ] {
            assert_eq!(http_date(at(seconds)), http);
            assert_eq!(parse_http_date(http), Some(at(seconds)));
            assert_eq!(short_time(at(seconds)), short);
            let iso = iso_time(at(seconds), 6);
            assert_eq!(
                iso.replace(['-', ':'], ""),
                short.replace('Z', ".000000+0000")
            );
        }
    }

    #[test]
    fn the_part_of_a_second_has_the_digits_of_the_caller() {
        let time = at(951_782_400) + Duration::from_nanos(12_345_678);
        assert_eq!(iso_time(time, 6), "2000-02-29T00:00:00.012345+00:00");
        assert_eq!(iso_time(time, 7), "2000-02-29T00:00:00.0123456+00:00");
        assert_eq!(iso_time(time, 0), "2000-02-29T00:00:00+00:00");
        assert_eq!(iso_time(time, 12), "2000-02-29T00:00:00.012345678+00:00");
        assert_eq!(unix_nanos(time), 951_782_400_012_345_678);
        assert_eq!(unix_nanos(UNIX_EPOCH - Duration::from_secs(1)), 0);
    }

    #[test]
    fn a_text_that_is_no_date_is_none() {
        for text in [
            "",
            "now",
            "Thu, 01 Jan 1970",
            "Thu, 01 Jan 1970 00:00:00",
            "Thu, 01 Jan 1970 00:00:00 CET",
            "Thu, 01 Jan 1970 00:00:00 GMT x",
            "Thu, 1 Jan 1970 00:00:00 GMT",
            "Tue, 31 Feb 2026 00:00:00 GMT",
            "Thu, 01 Jan 1969 00:00:00 GMT",
            "Thu, 01 Jan 99999 00:00:00 GMT",
            "Thu, 01 Jan 2026 24:00:00 GMT",
            "Thu, 01 Jan 2026 00:00:00:00 GMT",
            "Thu, +1 Jan 2026 00:00:00 GMT",
        ] {
            assert_eq!(parse_http_date(text), None, "{text}");
        }
    }
}
