//! Moments in saved data, compared exactly.

use agent_framework_core::types::Result;
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;

use crate::invalid;

/// A moment. .NET writes seven digits of a second and other programs more, so the digits stay a text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Instant {
    seconds: i64,
    /// The digits after the point, without zeros at the end. So the order of the texts is the order of the numbers.
    fraction: String,
}

impl Instant {
    /// Reads a time of RFC 3339 with its zone.
    pub(crate) fn read(value: &Value, name: &str) -> Result<Self> {
        value.as_str().and_then(parse).ok_or_else(|| {
            invalid(format!(
                "{name} must be an offset-bearing RFC 3339 timestamp (leap seconds unsupported)."
            ))
        })
    }

    /// The same moment with the digits that a clock has.
    pub(crate) fn of(at: DateTime<Utc>) -> Self {
        let fraction = format!("{:09}", at.timestamp_subsec_nanos());
        Self {
            seconds: at.timestamp(),
            fraction: fraction.trim_end_matches('0').to_owned(),
        }
    }
}

/// `2026-01-02T03:04:05.678+01:00`. The places of the digits are fixed up to the seconds.
fn parse(text: &str) -> Option<Instant> {
    let (head, tail) = text.split_at_checked(19)?;
    let head = head.as_bytes();
    let marks = [
        (4, b"--"),
        (7, b"--"),
        (10, b"Tt"),
        (13, b"::"),
        (16, b"::"),
    ];
    if !marks
        .iter()
        .all(|(place, mark)| head.get(*place).is_some_and(|byte| mark.contains(byte)))
    {
        return None;
    }
    let number = |start: usize, end: usize| digits(head.get(start..end)?);
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    // The other languages have no year 0.
    let year = i32::try_from(year).ok().filter(|year| *year > 0)?;
    let date = NaiveDate::from_ymd_opt(year, month, day)?;
    let time = date.and_hms_opt(number(11, 13)?, number(14, 16)?, number(17, 19)?)?;

    let (fraction, zone) = match tail.strip_prefix('.') {
        Some(rest) => {
            let end = rest.find(|letter: char| !letter.is_ascii_digit())?;
            rest.split_at_checked(end)
                .filter(|(digits, _)| !digits.is_empty())?
        }
        None => ("", tail),
    };
    Some(Instant {
        seconds: time.and_utc().timestamp() - offset(zone)?,
        fraction: fraction.trim_end_matches('0').to_owned(),
    })
}

/// The seconds of a zone.
fn offset(zone: &str) -> Option<i64> {
    let (sign, rest) = match zone.split_at_checked(1)? {
        ("Z" | "z", "") => return Some(0),
        ("+", rest) => (1, rest),
        ("-", rest) => (-1, rest),
        _ => return None,
    };
    let (hours, minutes) = rest
        .split_once(':')
        .filter(|(h, m)| h.len() == 2 && m.len() == 2)?;
    let (hours, minutes) = (digits(hours.as_bytes())?, digits(minutes.as_bytes())?);
    let is_valid = hours <= 23 && minutes <= 59;
    is_valid.then(|| sign * i64::from(hours * 3600 + minutes * 60))
}

fn digits(text: &[u8]) -> Option<u32> {
    text.iter().try_fold(0, |number, byte| {
        byte.is_ascii_digit()
            .then(|| number * 10 + u32::from(byte - b'0'))
    })
}
