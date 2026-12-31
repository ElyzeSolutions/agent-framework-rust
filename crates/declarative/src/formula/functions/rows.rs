//! Functions for one value that also take a table with one column: `Abs([1, -2])` is `[1, 2]`.

use std::borrow::Cow;

use super::Run;
use super::call::{Call, single};
use crate::formula::error::FormulaError;
use crate::formula::eval::{BLANK, Evaluated};
use crate::value::Value;

/// Evaluates the arguments and runs the function for them, or for each row.
pub(super) fn each(call: Call<'_>, run: Run) -> Evaluated<'_> {
    let values = (0..call.count()).map(|index| call.value(index));
    let values: Vec<_> = values.collect::<Result<_, _>>()?;
    for_each_row(call, &values, run)
}

/// Runs the function for these arguments. All tables of them go on together, and each other value is the same for all rows.
pub(super) fn for_each_row<'v>(
    call: Call<'v>,
    values: &[Cow<'_, Value>],
    run: Run,
) -> Evaluated<'v> {
    let tables = values.iter().filter_map(|value| value.as_table());
    let mut lengths = tables.map(<[_]>::len);
    let Some(length) = lengths.next() else {
        return one(call, values, run).map(Cow::Owned);
    };
    if lengths.any(|other| other != length) {
        return Err(call.fail("The tables have not the same number of rows"));
    }
    let mut results = Vec::new();
    for index in 0..length {
        call.reserve(1)?;
        call.spend(values.len())?;
        let row = values.iter().map(|value| {
            Cow::Borrowed(match value.as_table() {
                Some(rows) => rows.get(index).map_or(&BLANK, single),
                None => value,
            })
        });
        results.push(one(call, &row.collect::<Vec<_>>(), run)?);
    }
    Ok(Cow::Owned(Value::Table(results)))
}

fn one(call: Call<'_>, values: &[Cow<'_, Value>], run: Run) -> Result<Value, FormulaError> {
    let value = run(Call {
        given: Some(values),
        ..call
    })?;
    call.context.own(value, call.at)
}
