//! Times in saved data.

use chrono::{DateTime, NaiveDateTime, SecondsFormat, Utc};

/// The form of Python and .NET, for example `2026-01-02T03:04:05.678901+00:00`.
pub(crate) fn write(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::AutoSi, false)
}

/// Reads a time. One without a zone is UTC.
pub(crate) fn read(text: &str) -> Option<DateTime<Utc>> {
    if let Ok(at) = DateTime::parse_from_rfc3339(text) {
        return Some(at.to_utc());
    }
    let naive = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f");
    naive.ok().map(|at| at.and_utc())
}
