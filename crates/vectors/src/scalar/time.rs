//! Reads dates, times and durations, only to compare them.

use std::cmp::Ordering;

const SECOND: i128 = 1_000_000_000;
const DAY: i128 = 86_400 * SECOND;

/// A point in time, or a time of a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Moment {
    /// Nanoseconds, in UTC when the text has a zone.
    nanos: i128,
    has_zone: bool,
}

impl Moment {
    /// Nanoseconds since 1970 in UTC. `None` for a time without a zone.
    pub(crate) fn utc_nanos(&self) -> Option<i128> {
        self.has_zone.then_some(self.nanos)
    }

    /// A time with a zone and a time without one have no order.
    pub(super) fn compare(&self, other: &Self) -> Option<Ordering> {
        (self.has_zone == other.has_zone).then(|| self.nanos.cmp(&other.nanos))
    }
}

fn number(text: &str, length: usize) -> Option<i128> {
    let valid = text.len() == length && text.bytes().all(|digit| digit.is_ascii_digit());
    valid.then(|| text.parse().ok()).flatten()
}

fn is_between(value: i128, from: i128, to: i128) -> Option<i128> {
    (from..=to).contains(&value).then_some(value)
}

/// `2026-10-16` as the number of days since 1970.
pub(crate) fn parse_date(text: &str) -> Option<i128> {
    let mut parts = text.split('-');
    let year = number(parts.next()?, 4)?;
    let month = is_between(number(parts.next()?, 2)?, 1, 12)?;
    let day = number(parts.next()?, 2)?;
    if parts.next().is_some() {
        return None;
    }
    let is_leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_of_month = match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    is_between(day, 1, days_of_month)?;
    // Years start in March here, so that the leap day is the last day of a year.
    let year = if month <= 2 { year - 1 } else { year };
    let month = (month + 9) % 12;
    let leap_days = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    Some(year * 365 + leap_days + (month * 153 + 2) / 5 + day - 1 - 719_468)
}

/// `12:30:00.5+02:00`. The seconds and the zone can be missing.
pub(super) fn parse_time(text: &str) -> Option<Moment> {
    let (time, zone) = if let Some(time) = text.strip_suffix(['Z', 'z']) {
        (time, Some(0))
    } else if let Some(place) = text.rfind(['+', '-']) {
        let (time, zone) = text.split_at_checked(place)?;
        let (hours, minutes) = zone.get(1..)?.split_once(':')?;
        let hours = is_between(number(hours, 2)?, 0, 23)?;
        let minutes = is_between(number(minutes, 2)?, 0, 59)?;
        let size = (hours * 60 + minutes) * 60 * SECOND;
        (time, Some(if zone.starts_with('-') { -size } else { size }))
    } else {
        (text, None)
    };
    let mut parts = time.split(':');
    let hours = is_between(number(parts.next()?, 2)?, 0, 23)?;
    let minutes = is_between(number(parts.next()?, 2)?, 0, 59)?;
    let seconds = match parts.next() {
        Some(seconds) => {
            let (whole, part) = seconds.split_once('.').unwrap_or((seconds, "0"));
            is_between(number(whole, 2)?, 0, 60)? * SECOND + fraction(part)?
        }
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some(Moment {
        nanos: (hours * 60 + minutes) * 60 * SECOND + seconds - zone.unwrap_or(0),
        has_zone: zone.is_some(),
    })
}

/// `2026-10-16T01:00:00Z`.
pub(crate) fn parse_date_time(text: &str) -> Option<Moment> {
    let (date, time) = text.split_once(['T', 't', ' '])?;
    let time = parse_time(time)?;
    Some(Moment {
        nanos: parse_date(date)? * DAY + time.nanos,
        ..time
    })
}

/// The part after the point, in nanoseconds. More digits have no effect.
fn fraction(digits: &str) -> Option<i128> {
    let valid = !digits.is_empty() && digits.bytes().all(|digit| digit.is_ascii_digit());
    let digits: String = digits.chars().chain("000000000".chars()).take(9).collect();
    valid.then(|| digits.parse().ok()).flatten()
}

/// `P1DT2H30M0.5S`, in nanoseconds. Years and months have no fixed length, so they are not allowed.
pub(super) fn parse_duration(text: &str) -> Option<i128> {
    let (sign, text) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text),
    };
    let text = text.strip_prefix('P')?;
    let (days, times) = match text.split_once('T') {
        Some((_, "")) => return None,
        Some((days, times)) => (days, times),
        None => (text, ""),
    };
    if days.is_empty() && times.is_empty() {
        return None;
    }
    let days = units(days, &[('W', 7 * DAY), ('D', DAY)])?;
    let times = units(
        times,
        &[('H', 3600 * SECOND), ('M', 60 * SECOND), ('S', SECOND)],
    )?;
    Some(sign * (days + times))
}

/// Reads `2H30M`: each unit at most once and in this order.
fn units(mut text: &str, units: &[(char, i128)]) -> Option<i128> {
    let mut sum = 0_i128;
    for (letter, size) in units {
        let Some((amount, rest)) = text.split_once(*letter) else {
            continue;
        };
        let (whole, part) = amount.split_once('.').unwrap_or((amount, "0"));
        let whole: i128 = number(whole, whole.len()).filter(|_| !whole.is_empty())?;
        let part = fraction(part)?.checked_mul(*size)? / SECOND;
        sum = whole
            .checked_mul(*size)?
            .checked_add(part)?
            .checked_add(sum)?;
        text = rest;
    }
    text.is_empty().then_some(sum)
}
