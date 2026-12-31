//! Dates and times as numbers, as in `PowerFx`: the days since 30 December 1899.
//!
//! They live only inside of a formula. Its result has a text in the form of ISO 8601, so a checkpoint, a tool and another program read it.

use std::fmt;

use jiff::SignedDuration;
use jiff::civil::{DateTime, date};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

/// What a formula shows and keeps of a point in time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DateKind {
    Date,
    DateTime,
    Time,
}

/// The milliseconds of one day.
pub(crate) const DAY: i64 = 86_400_000;

/// The day zero. A time without a date is on this day.
pub(crate) const EPOCH: DateTime = date(1899, 12, 30).at(0, 0, 0, 0);

/// A date, a time, or both. It is a time of the clock on the wall, without a zone.
#[derive(Clone, Copy)]
pub(crate) struct Moment {
    kind: DateKind,
    /// Since the day zero.
    millis: i64,
}

impl Moment {
    /// None: the year is not 1 to 9999.
    pub(crate) fn new(kind: DateKind, millis: i64) -> Option<Self> {
        let millis = match kind {
            DateKind::Date => millis.div_euclid(DAY).checked_mul(DAY)?,
            DateKind::DateTime | DateKind::Time => millis,
        };
        let at = EPOCH
            .checked_add(SignedDuration::from_millis(millis))
            .ok()?;
        (1..=9999)
            .contains(&at.year())
            .then_some(Self { kind, millis })
    }

    pub(crate) fn of(kind: DateKind, at: DateTime) -> Option<Self> {
        let millis = at.duration_since(EPOCH).as_millis();
        Self::new(kind, i64::try_from(millis).ok()?)
    }

    /// The same as another number of days.
    pub(crate) fn of_days(kind: DateKind, days: Decimal) -> Option<Self> {
        let millis = days.checked_mul(Decimal::from(DAY))?.round().to_i64()?;
        Self::new(kind, millis)
    }

    pub(crate) fn kind(self) -> DateKind {
        self.kind
    }

    pub(crate) fn millis(self) -> i64 {
        self.millis
    }

    /// The date and the time. A time alone is on the day zero.
    pub(crate) fn civil(self) -> DateTime {
        // The constructor did the same step, so it always fits.
        EPOCH
            .checked_add(SignedDuration::from_millis(self.millis))
            .unwrap_or(EPOCH)
    }

    pub(crate) fn days(self) -> Decimal {
        Decimal::from(self.millis) / Decimal::from(DAY)
    }

    /// A date and a time make a date with a time. Two dates have no sum.
    pub(crate) fn plus(self, other: Self) -> Option<Self> {
        let kind = match (self.kind, other.kind) {
            (DateKind::Time, DateKind::Time) => DateKind::Time,
            (DateKind::Time, _) | (_, DateKind::Time) => DateKind::DateTime,
            _ => return None,
        };
        Self::new(kind, self.millis.checked_add(other.millis)?)
    }

    /// A date some hours before. The difference of two dates is a number and not here.
    pub(crate) fn minus_time(self, time: Self) -> Option<Self> {
        let millis = self.millis.checked_sub(time.millis)?;
        Self::new(DateKind::DateTime, millis)
    }

    pub(crate) fn plus_days(self, days: Decimal) -> Option<Self> {
        let more = Self::of_days(DateKind::Time, days)?;
        Self::new(self.kind, self.millis.checked_add(more.millis)?)
    }

    pub(crate) fn negated(self) -> Option<Self> {
        Self::new(self.kind, -self.millis)
    }

    /// The text that leaves a formula: `2024-01-05`, `2024-01-05T14:30:00` or `14:30:00`.
    pub(crate) fn to_iso(self) -> String {
        let at = self.civil();
        let millis = self.millis.rem_euclid(1000);
        let part = if millis == 0 {
            String::new()
        } else {
            format!(".{millis:03}")
        };
        match self.kind {
            DateKind::Date => at.strftime("%Y-%m-%d").to_string(),
            DateKind::DateTime => format!("{}{part}", at.strftime("%Y-%m-%dT%H:%M:%S")),
            DateKind::Time => format!("{}{part}", at.strftime("%H:%M:%S")),
        }
    }
}

/// The short form of a formula in English: `1/5/2024 2:30 PM`.
impl fmt::Display for Moment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let at = self.civil();
        if self.kind != DateKind::Time {
            write!(f, "{}/{}/{:04}", at.month(), at.day(), at.year())?;
        }
        if self.kind == DateKind::DateTime {
            f.write_str(" ")?;
        }
        if self.kind != DateKind::Date {
            let half = if at.hour() < 12 { "AM" } else { "PM" };
            write!(f, "{}:{:02} {half}", half_hour(at), at.minute())?;
        }
        Ok(())
    }
}

/// The hour from 1 to 12.
pub(crate) fn half_hour(at: DateTime) -> i8 {
    match at.hour() % 12 {
        0 => 12,
        hour => hour,
    }
}
