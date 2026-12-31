//! Makes dates: of numbers, of texts, and of the clock.

use jiff::civil::{Date, DateTime};
use jiff::{SignedDuration, Span};

use super::Function;
use super::call::{Call, give};
use crate::formula::error::FormulaError;
use crate::formula::eval::Evaluated;
use crate::formula::format;
use crate::value::date::{DateKind, EPOCH, Moment};
use crate::value::{Number, Value};

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("Date", 3, 3, |call| {
        finish(&call, DateKind::Date, civil_date(&call)?)
    }),
    Function::new("DateTime", 6, 7, |call| {
        let at = civil_date(&call)?;
        let at = at.and_then(|at| at.checked_add(span(&call, 3).ok()?).ok());
        finish(&call, DateKind::DateTime, at)
    }),
    Function::new("DateTimeValue", 1, 2, |call| {
        of_value(call, DateKind::DateTime)
    }),
    Function::new("DateValue", 1, 2, |call| of_value(call, DateKind::Date)),
    Function::new("Now", 0, 0, |call| {
        finish(&call, DateKind::DateTime, call.context.clock.now())
    }),
    Function::new("Time", 3, 4, |call| {
        let span = span(&call, 0)?;
        finish(&call, DateKind::Time, EPOCH.checked_add(span).ok())
    }),
    Function::new("TimeValue", 1, 2, |call| of_value(call, DateKind::Time)),
    Function::new("Today", 0, 0, |call| {
        finish(&call, DateKind::Date, call.context.clock.now())
    }),
];

/// The date as a value. None: it is outside of the calendar.
pub(super) fn finish<'v>(call: &Call<'v>, kind: DateKind, at: Option<DateTime>) -> Evaluated<'v> {
    let at = at.map(|at| match kind {
        DateKind::Time => at,
        // A date in the hour that a zone skips moves behind it.
        DateKind::Date | DateKind::DateTime => call.context.clock.valid(at),
    });
    let moment = at.and_then(|at| Moment::of(kind, at));
    let moment = moment.ok_or_else(|| outside(call))?;
    give(Value::Number(moment.into()))
}

pub(super) fn outside(call: &Call<'_>) -> FormulaError {
    call.fail("The date is not between the years 1 and 9999")
}

/// A whole number of an argument. A fraction goes away.
pub(super) fn whole(call: &Call<'_>, index: usize) -> Result<i64, FormulaError> {
    let number = call.number(index)?.truncated();
    number.ok_or_else(|| call.fail("The number is too large"))
}

/// The date of the arguments year, month and day. A month or a day that is too large goes on in the next year or month.
fn civil_date(call: &Call<'_>) -> Result<Option<DateTime>, FormulaError> {
    let (year, month, day) = (whole(call, 0)?, whole(call, 1)?, whole(call, 2)?);
    let year = i16::try_from(year)
        .ok()
        .filter(|year| (1..=9999).contains(year));
    let start = year.and_then(|year| Date::new(year, 1, 1).ok());
    let first = start.and_then(|date| plus_months(date.at(0, 0, 0, 0), month.checked_sub(1)?));
    Ok(first.and_then(|first| {
        let days = Span::new().try_days(day.checked_sub(1)?).ok()?;
        first.checked_add(days).ok()
    }))
}

/// Some months later. The day becomes the last one of a shorter month.
pub(super) fn plus_months(at: DateTime, months: i64) -> Option<DateTime> {
    at.checked_add(Span::new().try_months(months).ok()?).ok()
}

/// The hours, minutes, seconds and milliseconds of the arguments.
fn span(call: &Call<'_>, from: usize) -> Result<SignedDuration, FormulaError> {
    let mut millis = 0_i64;
    for (index, factor) in (from..call.count()).zip([3_600_000, 60_000, 1000, 1]) {
        let part = whole(call, index)?.checked_mul(factor);
        let sum = part.and_then(|part| millis.checked_add(part));
        millis = sum.ok_or_else(|| outside(call))?;
    }
    Ok(SignedDuration::from_millis(millis))
}

/// Reads a text, or takes the part of a date. Nothing stays nothing.
fn of_value(call: Call<'_>, kind: DateKind) -> Evaluated<'_> {
    let language = call.language(1)?;
    let value = call.value(0)?;
    let moment = match &*value {
        Value::Blank => return give(Value::Blank),
        Value::Text(text) if text.trim().is_empty() => return give(Value::Blank),
        Value::Text(text) => {
            call.spend(text.len())?;
            format::read_date(text, language, call.context.clock)
        }
        value => value.as_number().and_then(Number::as_moment),
    };
    let moment = moment.ok_or_else(|| call.fail("The text is not a date or a time"))?;
    let at = moment.civil();
    let at = match kind {
        DateKind::Time => EPOCH.date().to_datetime(at.time()),
        DateKind::Date | DateKind::DateTime => at,
    };
    let moment = Moment::of(kind, at).ok_or_else(|| outside(&call))?;
    give(Value::Number(moment.into()))
}
