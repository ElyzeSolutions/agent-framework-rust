//! Calculations.

use std::cmp::Ordering;

use rust_decimal::{Decimal, RoundingStrategy};

use super::call::{Call, give};
use super::{ANY, Function};
use crate::formula::convert;
use crate::formula::error::FormulaError;
use crate::formula::eval::Evaluated;
use crate::value::{Number, Operation, Value};

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("Abs", 1, 1, |call| {
        call.calculated(call.number(0)?.map(|value| value.abs(), f64::abs))
    }),
    Function::new("Average", 1, ANY, |call| {
        let numbers = numbers(call)?;
        let sum = sum(&numbers);
        call.calculated(sum.and_then(|sum| sum.calculate(Operation::Divide, numbers.len().into())))
    }),
    Function::new("Count", 1, 1, |call| {
        let rows = call.rows(0)?;
        call.spend(rows.len())?;
        let rows = rows.iter().map(convert::single);
        give(rows.filter(|row| row.as_number().is_some()).count())
    }),
    Function::new("CountA", 1, 1, |call| {
        let rows = call.rows(0)?;
        call.spend(rows.len())?;
        let rows = rows.iter().map(convert::single);
        give(rows.filter(|row| !row.is_blank()).count())
    }),
    Function::new("Int", 1, 1, |call| {
        call.calculated(call.number(0)?.map(|value| value.floor(), f64::floor))
    }),
    Function::new("Max", 1, ANY, |call| extreme(call, Ordering::Greater)),
    Function::new("Min", 1, ANY, |call| extreme(call, Ordering::Less)),
    Function::new("Mod", 2, 2, |call| {
        call.calculated(modulo(call.number(0)?, call.number(1)?))
    }),
    Function::new("Power", 2, 2, |call| {
        call.calculated(power(call.number(0)?, call.number(1)?))
    }),
    Function::new("Round", 2, 2, |call| {
        round(call, RoundingStrategy::MidpointAwayFromZero)
    }),
    Function::new("RoundDown", 2, 2, |call| {
        round(call, RoundingStrategy::ToZero)
    }),
    Function::new("RoundUp", 2, 2, |call| {
        round(call, RoundingStrategy::AwayFromZero)
    }),
    Function::new("Sqrt", 1, 1, |call| {
        let root = Number::from_f64(call.number(0)?.as_f64().sqrt());
        call.calculated(root.map(exact))
    }),
    Function::new("Sum", 1, ANY, |call| {
        let numbers = numbers(call)?;
        if numbers.is_empty() {
            return give(Value::Blank);
        }
        call.calculated(sum(&numbers))
    }),
    Function::new("Trunc", 1, 2, |call| round(call, RoundingStrategy::ToZero)),
];

/// All arguments, or the rows of a table, with a formula for each row when there is one. A blank row does not count.
fn numbers(call: Call<'_>) -> Result<Vec<Number>, FormulaError> {
    let first = call.value(0)?;
    if first.as_table().is_none() && !(first.is_blank() && call.count() == 1) {
        let operand = |index| {
            let value = call.value(index)?;
            call.context.operand(&value, call.argument(index)?.at)
        };
        return (0..call.count()).map(operand).collect();
    }
    let rows = call.rows_of(first)?;
    let mut numbers = Vec::new();
    for row in rows.iter() {
        call.spend(1)?;
        let value = if call.count() > 1 {
            call.in_row(row, |call| call.owned(1))?
        } else {
            call.keep(std::borrow::Cow::Borrowed(convert::single(row)))?
        };
        if !value.is_blank() {
            numbers.push(call.context.operand(&value, call.at)?);
        }
    }
    Ok(numbers)
}

fn sum(numbers: &[Number]) -> Option<Number> {
    numbers.iter().try_fold(Number::default(), |sum, number| {
        // The sum of dates is a number, as in `PowerFx`.
        sum.calculate(Operation::Add, number.as_plain())
    })
}

fn extreme(call: Call<'_>, wanted: Ordering) -> Evaluated<'_> {
    let found = numbers(call)?.into_iter().reduce(|best, number| {
        if number.partial_cmp(&best) == Some(wanted) {
            number
        } else {
            best
        }
    });
    give(found.map_or(Value::Blank, Value::Number))
}

/// The rest has the sign of the divisor: `Mod(-1, 3)` is 2.
fn modulo(number: Number, divisor: Number) -> Option<Number> {
    let rest = number.calculate(Operation::Remainder, divisor)?;
    let zero = Number::default();
    if rest != zero && (rest < zero) != (divisor < zero) {
        return rest.calculate(Operation::Add, divisor);
    }
    Some(rest)
}

/// A decimal shows `0.1` and not `0.1000000000000000055`.
fn exact(number: Number) -> Number {
    number.to_decimal().map_or(number, Number::from_decimal)
}

/// A power with a small whole exponent has no rounding error.
pub(in crate::formula) fn power(base: Number, exponent: Number) -> Option<Number> {
    let whole = exponent.as_i64().and_then(|value| u8::try_from(value).ok());
    if let Some(times) = whole
        && !base.is_float()
    {
        let result = (0..times).try_fold(Number::from(1), |result, _| {
            result.calculate(Operation::Multiply, base)
        });
        if result.is_some() {
            return result;
        }
    }
    Number::from_f64(base.as_f64().powf(exponent.as_f64())).map(exact)
}

/// Rounds to digits after the point. A negative number of digits rounds before the point.
fn round(call: Call<'_>, strategy: RoundingStrategy) -> Evaluated<'_> {
    let number = call.number(0)?;
    let digits = if call.count() > 1 {
        call.number(1)?.truncated().unwrap_or_default()
    } else {
        0
    };
    // A number without a decimal form is so large that it has no digits after the point.
    let Some(value) = number.to_decimal() else {
        return give(number);
    };
    // A decimal has at most 28 digits.
    let places = u32::try_from(digits.unsigned_abs().min(28)).unwrap_or(28);
    if digits >= 0 {
        return give(Number::from_decimal(
            value.round_dp_with_strategy(places, strategy),
        ));
    }
    let factor = Decimal::from_i128_with_scale(10_i128.pow(places), 0);
    let rounded = (value / factor).round_dp_with_strategy(0, strategy);
    call.calculated(rounded.checked_mul(factor).map(Number::from_decimal))
}
