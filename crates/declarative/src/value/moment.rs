//! Dates, times and durations that a person writes, as texts of one form.
//!
//! A formula has no dates of its own, so a date is a text in the order of ISO 8601. Such texts compare in the right order.

use std::ops::RangeInclusive;

/// The date of `2023-12-25`, `12/25/2023` or a date with a time.
pub(crate) fn date(text: &str) -> Option<String> {
    read(text).map(|(date, _, _)| date)
}

/// The date and the time of `2023-12-25 10:30` or `12/25/2023 10:30:00 AM +02:00`. A date alone begins at midnight.
pub(crate) fn date_time(text: &str) -> Option<String> {
    read(text).map(|(date, time, zone)| format!("{date}T{time}{zone}"))
}

/// The same without the zone, as the clock of the person shows it.
pub(crate) fn local_date_time(text: &str) -> Option<String> {
    read(text).map(|(date, time, _)| format!("{date}T{time}"))
}

/// A duration as `days.hours:minutes:seconds`, for example `10.12:30:45` or `1:30`.
pub(crate) fn duration(text: &str) -> Option<String> {
    let mut reader = Reader(text.trim());
    let sign = if reader.sign('-') { "-" } else { "" };
    let mut hour = reader.number(1..=8)?;
    let mut days = String::new();
    if reader.sign('.') {
        days = format!("{hour}.");
        hour = reader.number(1..=2)?;
    }
    let rest = reader.minutes()?;
    let is_whole = hour < 24 && reader.0.is_empty();
    is_whole.then(|| format!("{sign}{days}{hour:02}{rest}"))
}

/// Date, time and zone.
fn read(text: &str) -> Option<(String, String, String)> {
    let mut reader = Reader(text.trim());
    let date = reader.date()?;
    if reader.0.is_empty() {
        return Some((date, "00:00:00".to_owned(), String::new()));
    }
    if !reader.sign('T') && !reader.spaces() {
        return None;
    }
    let time = reader.time()?;
    reader.spaces();
    let zone = reader.zone()?;
    reader.0.is_empty().then_some((date, time, zone))
}

/// Reads a text sign by sign.
struct Reader<'t>(&'t str);

impl<'t> Reader<'t> {
    fn digits(&mut self, count: RangeInclusive<usize>) -> Option<&'t str> {
        let len = self.0.bytes().take_while(u8::is_ascii_digit).count();
        let (digits, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        count.contains(&len).then_some(digits)
    }

    fn number(&mut self, digits: RangeInclusive<usize>) -> Option<u32> {
        self.digits(digits)?.parse().ok()
    }

    /// A number after a sign.
    fn next(&mut self, sign: char, digits: RangeInclusive<usize>) -> Option<u32> {
        if self.sign(sign) {
            self.number(digits)
        } else {
            None
        }
    }

    fn sign(&mut self, sign: char) -> bool {
        let rest = self.0.strip_prefix(sign);
        self.0 = rest.unwrap_or(self.0);
        rest.is_some()
    }

    fn spaces(&mut self) -> bool {
        let rest = self.0.trim_start();
        let found = rest.len() < self.0.len();
        self.0 = rest;
        found
    }

    fn date(&mut self) -> Option<String> {
        let first = self.number(1..=4)?;
        let (year, month, day) = if self.0.starts_with('-') {
            let month = self.next('-', 1..=2)?;
            (first, month, self.next('-', 1..=2)?)
        } else {
            let day = self.next('/', 1..=2)?;
            (self.next('/', 4..=4)?, first, day)
        };
        let is_date = year >= 1_000 && (1..=days_of(month, year)).contains(&day);
        is_date.then(|| format!("{year:04}-{month:02}-{day:02}"))
    }

    /// `10:30`, `10:30:15.5` or `10:30 PM`.
    fn time(&mut self) -> Option<String> {
        let mut hour = self.number(1..=2)?;
        let rest = self.minutes()?;
        let after = self.0.trim_start();
        let half = after.get(..2).unwrap_or_default().to_ascii_lowercase();
        if matches!(half.as_str(), "am" | "pm") {
            if !(1..=12).contains(&hour) {
                return None;
            }
            hour = hour % 12 + if half == "pm" { 12 } else { 0 };
            self.0 = after.get(2..)?;
        }
        (hour < 24).then(|| format!("{hour:02}{rest}"))
    }

    /// The minutes and the seconds after an hour.
    fn minutes(&mut self) -> Option<String> {
        let minute = self.next(':', 2..=2)?;
        let second = if self.0.starts_with(':') {
            self.next(':', 2..=2)?
        } else {
            0
        };
        let fraction = if self.sign('.') {
            format!(".{}", self.digits(1..=7)?)
        } else {
            String::new()
        };
        let is_time = minute < 60 && second < 60;
        is_time.then(|| format!(":{minute:02}:{second:02}{fraction}"))
    }

    /// `Z` or `+02:00`. Nothing is a time without a zone.
    fn zone(&mut self) -> Option<String> {
        if self.0.is_empty() {
            return Some(String::new());
        }
        if self.sign('Z') {
            return Some("Z".to_owned());
        }
        let sign = if self.sign('+') { '+' } else { '-' };
        if sign == '-' && !self.sign('-') {
            return None;
        }
        let hour = self.number(2..=2)?;
        let minute = self.next(':', 2..=2)?;
        let is_zone = hour <= 14 && minute < 60;
        is_zone.then(|| format!("{sign}{hour:02}:{minute:02}"))
    }
}

/// How many days a month has. Nothing for a month that does not exist.
fn days_of(month: u32, year: u32) -> u32 {
    let is_leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    }
}
