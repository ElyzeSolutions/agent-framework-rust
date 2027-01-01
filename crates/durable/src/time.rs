//! Times in saved data.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Datelike as _, NaiveDateTime, SecondsFormat, TimeDelta, Utc};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serializer};

/// The form of Python and .NET, for example `2026-01-02T03:04:05.678901+00:00`.
pub(crate) fn write(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::AutoSi, false)
}

/// The last time that Python and .NET can write.
fn last() -> DateTime<Utc> {
    let day = chrono::NaiveDate::from_ymd_opt(9999, 12, 31);
    let last = day.and_then(|day| day.and_hms_nano_opt(23, 59, 59, 999_999_999));
    last.unwrap_or_default().and_utc()
}

/// The time of a clock of this computer. `None`: it is outside of the years 1 to 9999, and the scheduler, Python and .NET have no such time.
pub(crate) fn of_clock(at: SystemTime) -> Option<DateTime<Utc>> {
    let (seconds, nanos) = match at.duration_since(UNIX_EPOCH) {
        Ok(since) => (i64::try_from(since.as_secs()).ok()?, since.subsec_nanos()),
        Err(error) => {
            let before = error.duration();
            let seconds = i64::try_from(before.as_secs()).ok()?.checked_neg()?;
            match before.subsec_nanos() {
                0 => (seconds, 0),
                nanos => (seconds.checked_sub(1)?, 1_000_000_000 - nanos),
            }
        }
    };
    let at = DateTime::from_timestamp(seconds, nanos)?;
    (at.year() >= 1 && at <= last()).then_some(at)
}

/// The time after a pause. `None`: Python and .NET have no such time.
pub(crate) fn after(at: DateTime<Utc>, pause: Duration) -> Option<DateTime<Utc>> {
    let end = at.checked_add_signed(TimeDelta::from_std(pause).ok()?)?;
    (end <= last()).then_some(end)
}

/// The longest pause that has a time at its end.
pub(crate) fn longest(from: DateTime<Utc>) -> Duration {
    (last() - from).to_std().unwrap_or_default()
}

/// Reads a time. One without a zone is UTC.
pub(crate) fn read(text: &str) -> Option<DateTime<Utc>> {
    if let Ok(at) = DateTime::parse_from_rfc3339(text) {
        return Some(at.to_utc());
    }
    let naive = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f");
    naive.ok().map(|at| at.and_utc())
}

/// For `#[serde(with = "crate::time")]`.
pub(crate) fn serialize<S: Serializer>(at: &DateTime<Utc>, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&write(*at))
}

/// For `#[serde(with = "crate::time")]`.
pub(crate) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<DateTime<Utc>, D::Error> {
    let text = String::deserialize(from)?;
    read(&text).ok_or_else(|| D::Error::custom("not a time"))
}
