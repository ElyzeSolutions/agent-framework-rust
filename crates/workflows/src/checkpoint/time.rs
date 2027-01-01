//! Times as text. The crate needs only these two functions, so it has no dependency for it.

use std::time::{SystemTime, UNIX_EPOCH};

const DAY: i128 = 86_400;

/// The time of now, for example `2026-01-02T03:04:05.678901+00:00`.
pub(crate) fn now() -> String {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = i128::from(since.as_secs());
    let (year, month, day) = date(seconds.div_euclid(DAY));
    let rest = seconds.rem_euclid(DAY);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:06}+00:00",
        rest / 3600,
        rest / 60 % 60,
        rest % 60,
        since.subsec_micros()
    )
}

/// The days since 1970 as a date. Each era of 400 years has the same number of days.
fn date(days: i128) -> (i128, i128, i128) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    // The year begins in March here, so the leap day is at its end.
    let month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year_of_era + era * 400 + i128::from(month <= 2);
    (year, month, day)
}

fn days(year: i128, month: i128, day: i128) -> i128 {
    let year = year - i128::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

/// Microseconds since 1970. A time without a zone is UTC. A text that is no time is older than each time.
pub(crate) fn parse(text: &str) -> Option<i128> {
    let (date, time) = text.split_once(['T', ' ']).unwrap_or((text, "00:00:00"));
    let date = day(date)?;
    let (time, offset) = match time.find(['Z', 'z', '+', '-']) {
        Some(place) => {
            let (time, zone) = time.split_at_checked(place)?;
            (time, offset(zone)?)
        }
        None => (time, 0),
    };
    let (time, fraction) = time.split_once('.').unwrap_or((time, ""));
    let mut parts = time.splitn(3, ':');
    let hours = number(parts.next()?, 23)?;
    let minutes = number(parts.next()?, 59)?;
    let seconds = number(parts.next().unwrap_or("0"), 59)?;
    let micros: String = fraction.chars().chain("000000".chars()).take(6).collect();
    let micros = number(&micros, 999_999)?;
    let seconds = date * DAY + hours * 3600 + minutes * 60 + seconds - offset;
    Some(seconds * 1_000_000 + micros)
}

/// Digits without a sign, up to this number.
fn number(text: &str, most: i128) -> Option<i128> {
    let is_plain = text.bytes().all(|byte| byte.is_ascii_digit());
    let number = text.parse().ok().filter(|_| is_plain)?;
    (number <= most).then_some(number)
}

/// The days since 1970 of a date such as `2026-01-02`. February has no day 30.
fn day(text: &str) -> Option<i128> {
    let mut parts = text.splitn(3, '-');
    let year = number(parts.next()?, 9999)?;
    let month = number(parts.next()?, 12)?;
    let day = number(parts.next()?, 31)?;
    let days = days(year, month, day);
    (date(days) == (year, month, day)).then_some(days)
}

/// The seconds of a zone such as `Z` or `+02:00`.
fn offset(zone: &str) -> Option<i128> {
    let sign = match zone.chars().next()? {
        'Z' | 'z' => return Some(0),
        '-' => -1,
        _ => 1,
    };
    let digits: String = zone.chars().filter(char::is_ascii_digit).collect();
    let hours = number(digits.get(..2)?, 23)?;
    let minutes = number(digits.get(2..4).unwrap_or("0"), 59)?;
    Some(sign * (hours * 3600 + minutes * 60))
}
