//! Values by chance. The program can choose where they come from.

use std::borrow::Cow;

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use uuid::Uuid;

use super::Function;
use super::call::{Call, give};
use crate::formula::error::{FormulaError, code};
use crate::formula::eval::Evaluated;
use crate::value::{Number, Value};

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("GUID", 0, 1, guid),
    Function::new("Rand", 0, 0, |call| {
        give(Value::float(call.random()?.fraction()))
    }),
    Function::new("RandBetween", 2, 2, between),
    Function::new("Shuffle", 1, 1, shuffle),
];

/// A new name, or a text in the usual form of one.
fn guid(call: Call<'_>) -> Evaluated<'_> {
    if call.count() == 0 {
        let bytes = call.random()?.next().to_be_bytes();
        let id = uuid::Builder::from_random_bytes(bytes).into_uuid();
        return give(id.to_string());
    }
    let value = call.value(0)?;
    if value.is_blank() {
        return give(Value::Blank);
    }
    let id = read(call.text_of(value, 0)?.trim());
    let id = id.ok_or_else(|| call.fail("The text is no GUID"))?;
    give(id.to_string())
}

/// 32 digits, also with hyphens, and then also in brackets.
fn read(text: &str) -> Option<Uuid> {
    let pairs = [('{', '}'), ('(', ')')];
    let inner = pairs
        .iter()
        .find_map(|(start, end)| text.strip_prefix(*start)?.strip_suffix(*end));
    match (inner, text.len()) {
        (Some(inner), 38) => Uuid::try_parse(inner).ok(),
        (None, 32 | 36) => Uuid::try_parse(text).ok(),
        _ => None,
    }
}

/// A whole number, with both ends. Without a whole number between them it is the next one above, as in `PowerFx`.
fn between(call: Call<'_>) -> Evaluated<'_> {
    let ends = (call.number(0)?.to_decimal(), call.number(1)?.to_decimal());
    let fail = |text: &str| FormulaError::coded(call.at, code::NUMERIC, text);
    let large = || fail("The numbers are too large");
    let (Some(bottom), Some(top)) = ends else {
        return Err(large());
    };
    if bottom > top {
        return Err(fail("The first number must not be above the second one"));
    }
    let (bottom, top) = (bottom.ceil(), top.floor().max(bottom.ceil()));
    let count = top
        .checked_sub(bottom)
        .and_then(|width| width.to_u128()?.checked_add(1));
    let step = call.random()?.below(count.ok_or_else(large)?);
    let step = i128::try_from(step).ok();
    let step = step.and_then(|step| Decimal::try_from_i128_with_scale(step, 0).ok());
    let number = step.and_then(|step| bottom.checked_add(step));
    call.calculated(number.map(Number::from_decimal))
}

/// The rows in another order. Each order has the same chance.
fn shuffle(call: Call<'_>) -> Evaluated<'_> {
    let table = call.value(0)?;
    if table.is_blank() {
        return Ok(table);
    }
    let rows = call.rows_of(table)?;
    let rows = rows.iter().map(|row| call.keep(Cow::Borrowed(row)));
    let mut rows: Vec<_> = rows.collect::<Result<_, _>>()?;
    for last in (1..rows.len()).rev() {
        let place = call.random()?.below(last as u128 + 1);
        rows.swap(last, usize::try_from(place).unwrap_or(last));
    }
    give(Value::Table(rows))
}
