//! Reads the parts of a date and moves it.

use jiff::civil::DateTime;
use jiff::{SignedDuration, Timestamp};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use super::Function;
use super::call::{Call, give};
use super::moments::{finish, outside, plus_months, whole};
use crate::formula::error::FormulaError;
use crate::formula::eval::Evaluated;
use crate::formula::format;
use crate::formula::options::{UNITS, WEEK_STARTS};
use crate::value::Value;
use crate::value::date::{DAY, DateKind, Moment};

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("DateAdd", 2, 3, date_add),
    Function::new("DateDiff", 2, 3, date_diff),
    // Nothing is the day zero of January 1900, as in Excel.
    Function::new("Day", 1, 1, |call| part(call, 0, |at| at.day().into())),
    Function::new("EDate", 2, 2, |call| {
        let day = moment(&call, 0)?.civil().start_of_day();
        let at = plus_months(day, whole(&call, 1)?);
        finish(&call, DateKind::Date, at)
    }),
    Function::new("EOMonth", 2, 2, |call| {
        let day = moment(&call, 0)?.civil().start_of_day();
        let at = plus_months(day.first_of_month(), whole(&call, 1)?);
        finish(&call, DateKind::Date, at.map(DateTime::last_of_month))
    }),
    Function::new("Hour", 1, 1, |call| part(call, 0, |at| at.hour().into())),
    Function::new("IsToday", 1, 1, |call| {
        let now = call.clock().now().map(DateTime::date);
        give(now == Some(moment(&call, 0)?.civil().date()))
    }),
    Function::new("Minute", 1, 1, |call| {
        part(call, 0, |at| at.minute().into())
    }),
    Function::new("Month", 1, 1, |call| part(call, 1, |at| at.month().into())),
    Function::new("Second", 1, 1, |call| {
        part(call, 0, |at| at.second().into())
    }),
    Function::new("TimeZoneOffset", 0, 1, |call| {
        let clock = call.clock();
        let at = if call.count() == 0 {
            clock.now().ok_or_else(|| outside(&call))?
        } else {
            moment(&call, 0)?.civil()
        };
        give(-clock.offset(at).seconds() / 60)
    }),
    Function::new("WeekNum", 1, 2, |call| {
        let at = moment(&call, 0)?.civil();
        let (start, is_from_zero) = week_start(&call)?;
        if is_from_zero {
            return Err(call.fail("'WeekNum' does not take 'MondayZero'"));
        }
        let first = at.date().first_of_year().weekday();
        let before = (first.to_sunday_zero_offset() - start).rem_euclid(7);
        give(i32::from(
            (at.day_of_year() - 1 + i16::from(before)) / 7 + 1,
        ))
    }),
    Function::new("Weekday", 1, 2, |call| {
        let day = moment(&call, 0)?.civil().weekday().to_sunday_zero_offset();
        let (start, is_from_zero) = week_start(&call)?;
        let place = (day - start).rem_euclid(7) + i8::from(!is_from_zero);
        give(i32::from(place))
    }),
    Function::new("Year", 1, 1, |call| part(call, 1900, |at| at.year().into())),
];

/// The date of an argument. A number counts days, and nothing is the day zero.
fn moment(call: &Call<'_>, index: usize) -> Result<Moment, FormulaError> {
    moment_of(call, &*call.value(index)?)
}

fn moment_of(call: &Call<'_>, value: &Value) -> Result<Moment, FormulaError> {
    let moment = match value {
        Value::Text(text) => {
            call.spend(text.len())?;
            let read = format::read_date(text, format::AMERICAN, call.clock());
            return read.ok_or_else(|| call.fail("The text is not a date or a time"));
        }
        Value::Blank => Moment::new(DateKind::DateTime, 0),
        Value::Number(number) => number.as_moment().or_else(|| {
            let days = number.to_decimal()?;
            Moment::of_days(DateKind::DateTime, days)
        }),
        value => {
            let kind = value.kind();
            return Err(call.fail(format!("There is {kind}, but a date is necessary")));
        }
    };
    moment.ok_or_else(|| outside(call))
}

/// One number of a date, or the one for a missing date.
fn part(call: Call<'_>, missing: i32, read: fn(DateTime) -> i32) -> Evaluated<'_> {
    let value = call.value(0)?;
    if value.is_blank() {
        return give(missing);
    }
    give(read(moment_of(&call, &value)?.civil()))
}

/// The first day of the week from 0 for Sunday, and if the days count from zero.
fn week_start(call: &Call<'_>) -> Result<(i8, bool), FormulaError> {
    let name = call.option(1, WEEK_STARTS, "Sunday")?;
    if name == "MondayZero" {
        return Ok((1, true));
    }
    let place = WEEK_STARTS.iter().position(|known| *known == name);
    Ok((
        place
            .and_then(|place| i8::try_from(place).ok())
            .unwrap_or(0),
        false,
    ))
}

/// The milliseconds of a unit. None: the unit has not always the same length.
fn millis_of(unit: &str) -> Option<i64> {
    match unit {
        "Milliseconds" => Some(1),
        "Seconds" => Some(1000),
        "Minutes" => Some(60_000),
        "Hours" => Some(3_600_000),
        "Days" => Some(DAY),
        _ => None,
    }
}

/// Moves a date. A day keeps the hour on the wall, and an hour is always an hour, also when the clock changes in between.
fn date_add(call: Call<'_>) -> Evaluated<'_> {
    let (from, count) = (moment(&call, 0)?, call.number(1)?);
    let unit = call.option(2, UNITS, "Days")?;
    let kind = from.kind();
    let at = from.civil();
    let Some(length) = millis_of(unit) else {
        let factor = match unit {
            "Months" => 1,
            "Quarters" => 3,
            _ => 12,
        };
        let months = count
            .truncated()
            .and_then(|count| count.checked_mul(factor));
        let at = months.and_then(|months| plus_months(at, months));
        return finish(&call, kind, at);
    };
    let millis = count.to_decimal().and_then(|count| {
        let millis = count.checked_mul(Decimal::from(length))?;
        // The digits after the third one come from a fraction such as 1/3.
        millis.round_dp(3).trunc().to_i64()
    });
    let step = SignedDuration::from_millis(millis.ok_or_else(|| outside(&call))?);
    let is_on_wall = unit == "Days" || kind == DateKind::Time;
    let at = if is_on_wall {
        at.checked_add(step).ok()
    } else {
        let clock = call.clock();
        let start: Option<Timestamp> = clock.timestamp(at);
        let end = start.and_then(|start| start.checked_add(step).ok());
        end.map(|end| clock.wall(end))
    };
    finish(&call, kind, at)
}

/// Counts how many borders of a unit are between two dates: from 10:59 to 11:01 it is one hour.
fn date_diff(call: Call<'_>) -> Evaluated<'_> {
    let (from, to) = (moment(&call, 0)?, moment(&call, 1)?);
    let unit = call.option(2, UNITS, "Days")?;
    let (start, end) = (from.civil(), to.civil());
    if let Some(length) = millis_of(unit) {
        // A day of the calendar is a day, also when it has 23 hours.
        let moved = if unit == "Days" {
            0
        } else {
            let clock = call.clock();
            i64::from(clock.offset(start).seconds() - clock.offset(end).seconds()) * 1000
        };
        let end = (to.millis() + moved).div_euclid(length);
        return give(end - from.millis().div_euclid(length));
    }
    let months = |at: DateTime| i32::from(at.year()) * 12 + i32::from(at.month()) - 1;
    let length = match unit {
        "Months" => 1,
        "Quarters" => 3,
        _ => 12,
    };
    give(months(end).div_euclid(length) - months(start).div_euclid(length))
}
