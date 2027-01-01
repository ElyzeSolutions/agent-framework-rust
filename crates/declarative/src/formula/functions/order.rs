//! Sorts the rows of a table. Rows with the same value keep their order, and blank values are always at the end.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::HashMap;

use super::call::{Call, cell, column, give, single};
use super::columns::Columns;
use super::{ANY, Form, Function};
use crate::formula::error::FormulaError;
use crate::formula::eval::{BLANK, Evaluated};
use crate::formula::{collate, convert, options};
use crate::value::{Number, Same, Value};

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("Sort", 2, 3, |call| {
        let is_descending = is_descending(call, 2)?;
        let rows = call.rows(0)?;
        let values = rows
            .iter()
            .map(|row| call.in_row(row, |call| call.owned(1)));
        let key = Key::new(call, values.collect::<Result<_, _>>()?, is_descending)?;
        arrange(call, &rows, &[key])
    })
    .form(Form::Rows),
    Function::new("SortByColumns", 2, ANY, by_columns).form(Form::Rows),
];

fn is_descending(call: Call<'_>, index: usize) -> Result<bool, FormulaError> {
    let orders = options::ORDERS;
    Ok(call.option(index, orders, "Ascending")? == "Descending")
}

/// `SortByColumns(table, column, order, column, order, ...)`, or a column and a table with its values in the wanted order.
fn by_columns(call: Call<'_>) -> Evaluated<'_> {
    let rows = call.rows(0)?;
    let columns = Columns::of(call, &rows)?;
    let mut keys = Vec::new();
    for index in (1..call.count()).step_by(2) {
        let name = column(call.argument(index)?)?;
        columns.check(call, name)?;
        let cells = rows.iter().map(|row| cell(row, name).unwrap_or(&BLANK));
        let order = if index + 1 < call.count() {
            Some(call.value(index + 1)?)
        } else {
            None
        };
        if call.count() == 3
            && let Some(wanted) = order.as_ref().and_then(|order| order.as_table())
        {
            let places = places(call, wanted, cells)?;
            keys.push(Key::new(call, places, false)?);
            break;
        }
        let values = cells.map(|value| call.keep(Cow::Borrowed(value)));
        let order = order.map(|order| call.option_of(order, index + 1, options::ORDERS));
        let is_descending = order.transpose()? == Some("Descending");
        let values = values.collect::<Result<_, _>>()?;
        keys.push(Key::new(call, values, is_descending)?);
    }
    arrange(call, &rows, &keys)
}

/// The place of each value in the wanted order. A value that is not in it comes after all others.
fn places<'r>(
    call: Call<'_>,
    wanted: &[Value],
    values: impl Iterator<Item = &'r Value>,
) -> Result<Vec<Value>, FormulaError> {
    let mut known = HashMap::new();
    for (place, value) in wanted.iter().map(single).enumerate() {
        call.reserve(1)?;
        call.context.read(value, call.at)?;
        if known.insert(Same(value), place).is_some() {
            return Err(call.fail("The order has a value two times"));
        }
    }
    let places = values.map(|value| {
        call.reserve(1)?;
        call.context.read(value, call.at)?;
        Ok(if value.is_blank() {
            Value::Blank
        } else {
            known
                .get(&Same(value))
                .map_or(wanted.len(), |place| *place)
                .into()
        })
    });
    places.collect()
}

/// One value for each row, and in which direction it sorts.
struct Key {
    values: Vec<Value>,
    is_descending: bool,
}

impl Key {
    fn new(
        call: Call<'_>,
        mut values: Vec<Value>,
        is_descending: bool,
    ) -> Result<Self, FormulaError> {
        let mut known = None;
        for value in &values {
            // The value is compared with some others, and the more rows, the more of them.
            let characters = value.as_text().map_or(0, str::len);
            call.spend(characters.saturating_add(8).saturating_mul(8))?;
            if value.is_blank() {
                continue;
            }
            if matches!(value, Value::Record(_) | Value::Table(_)) {
                return Err(call.fail(format!("The order of {} is not known", value.kind())));
            }
            let kind = std::mem::discriminant(value);
            if *known.get_or_insert(kind) != kind {
                return Err(call.fail("The values for the rows have different kinds"));
            }
        }
        // A decimal and a floating point number compare only nearly, so one column has only one of the kinds.
        let is_nearly = |value: &Value| value.as_number().is_some_and(Number::is_float);
        if values.iter().any(is_nearly) {
            for value in &mut values {
                if let Value::Number(number) = value {
                    *number = Number::from_f64(number.as_f64()).unwrap_or(*number);
                }
            }
        }
        Ok(Self {
            values,
            is_descending,
        })
    }

    fn compare(&self, left: usize, right: usize) -> Ordering {
        let value = |place: usize| self.values.get(place).unwrap_or(&BLANK);
        let order = match (value(left), value(right)) {
            (Value::Blank, Value::Blank) => return Ordering::Equal,
            (Value::Blank, _) => return Ordering::Greater,
            (_, Value::Blank) => return Ordering::Less,
            (Value::Text(left), Value::Text(right)) => collate::compare(left, right),
            (left, right) => convert::compare(left, right).unwrap_or(Ordering::Equal),
        };
        if self.is_descending {
            order.reverse()
        } else {
            order
        }
    }
}

/// The rows in the order of the first key. The next one decides where it has the same value.
fn arrange<'v>(call: Call<'v>, rows: &[Value], keys: &[Key]) -> Evaluated<'v> {
    let mut places: Vec<usize> = (0..rows.len()).collect();
    places.sort_by(|left, right| {
        let mut orders = keys.iter().map(|key| key.compare(*left, *right));
        orders
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
    });
    let rows = places.into_iter().filter_map(|place| rows.get(place));
    let rows = rows.map(|row| call.keep(Cow::Borrowed(row)));
    give(Value::Table(rows.collect::<Result<_, _>>()?))
}
