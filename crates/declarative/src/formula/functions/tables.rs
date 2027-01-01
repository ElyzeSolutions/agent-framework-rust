//! Tables. In a formula for a row, the fields of the row are names, and `ThisRecord` is the row itself. A row that is no record has the
//! name `Value`.

use std::borrow::Cow;

use super::call::{Call, cell, column, give, pick};
use super::columns::Columns;
use super::{ANY, Form, Function};
use crate::formula::error::FormulaError;
use crate::formula::eval::Evaluated;
use crate::formula::syntax::ExprKind;
use crate::value::{Number, Operation, Value, without_doubles};

/// The most rows of `Sequence`.
const MAX_SEQUENCE: usize = 50_000;

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("CountIf", 2, ANY, |call| {
        let rows = call.rows(0)?;
        let mut count = 0_usize;
        for row in rows.iter() {
            count += usize::from(fits(call, row, 1)?);
        }
        give(count)
    })
    .form(Form::Rows),
    Function::new("CountRows", 1, 1, |call| give(call.rows(0)?.len())),
    Function::new("Distinct", 2, 2, distinct).form(Form::Rows),
    Function::new("Filter", 2, ANY, |call| {
        let rows = call.rows(0)?;
        let mut found = Vec::new();
        for row in rows.iter() {
            if fits(call, row, 1)? {
                found.push(call.keep(Cow::Borrowed(row))?);
            }
        }
        give(Value::Table(found))
    })
    .form(Form::Rows),
    Function::new("First", 1, 1, |call| Ok(pick(call.rows(0)?, 0))),
    Function::new("FirstN", 1, 2, |call| {
        let (rows, count) = (call.rows(0)?, count(call)?);
        part(call, rows.get(..count.min(rows.len())))
    }),
    Function::new("ForAll", 2, 2, |call| {
        let rows = call.rows(0)?;
        let results = rows.iter().map(|row| {
            call.reserve(1)?;
            call.in_row(row, |call| call.owned(1))
        });
        give(Value::Table(results.collect::<Result<_, _>>()?))
    })
    .form(Form::Rows),
    Function::new("Index", 2, 2, |call| {
        let rows = call.rows(0)?;
        let place = call.size(1)?.checked_sub(1);
        let place = place.filter(|place| *place < rows.len());
        let place = place.ok_or_else(|| call.fail("The table has no row at this place"))?;
        Ok(pick(rows, place))
    }),
    Function::new("Last", 1, 1, |call| {
        let rows = call.rows(0)?;
        let last = rows.len().saturating_sub(1);
        Ok(pick(rows, last))
    }),
    Function::new("LastN", 1, 2, |call| {
        let (rows, count) = (call.rows(0)?, count(call)?);
        part(call, rows.get(rows.len().saturating_sub(count)..))
    }),
    Function::new("LookUp", 2, 3, |call| {
        let rows = call.rows(0)?;
        for row in rows.iter() {
            let is_wanted = call.in_row(row, |call| call.boolean(1))?;
            if is_wanted && call.count() > 2 {
                return call.in_row(row, |call| call.owned(2)).map(Cow::Owned);
            }
            if is_wanted {
                return call.keep(Cow::Borrowed(row)).map(Cow::Owned);
            }
        }
        give(Value::Blank)
    })
    .form(Form::Rows),
    Function::new("Search", 3, ANY, search).form(Form::Rows),
    Function::new("Sequence", 1, 3, sequence),
    Function::new("Table", 0, ANY, table),
];

/// True when all conditions from this argument on are true for the row.
fn fits(call: Call<'_>, row: &Value, from: usize) -> Result<bool, FormulaError> {
    call.spend(1)?;
    call.in_row(row, |call| {
        for index in from..call.count() {
            if !call.boolean(index)? {
                return Ok(false);
            }
        }
        Ok(true)
    })
}

/// The number of rows for `FirstN` and `LastN`: one without an argument.
fn count(call: Call<'_>) -> Result<usize, FormulaError> {
    if call.count() > 1 {
        call.size(1)
    } else {
        Ok(1)
    }
}

fn part<'v>(call: Call<'v>, rows: Option<&[Value]>) -> Evaluated<'v> {
    let rows = rows.unwrap_or_default().iter();
    let rows: Result<Vec<_>, _> = rows.map(|row| call.keep(Cow::Borrowed(row))).collect();
    give(Value::Table(rows?))
}

/// The different results of a formula for each row.
fn distinct(call: Call<'_>) -> Evaluated<'_> {
    let rows = call.rows(0)?;
    let mut results = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        call.reserve(1)?;
        results.push(call.in_row(row, |call| call.owned(1))?);
    }
    give(Value::Table(without_doubles(results)))
}

/// The rows where one of the columns has the text. Capital letters do not count, and an empty text is everywhere.
fn search(call: Call<'_>) -> Evaluated<'_> {
    let rows = call.rows(0)?;
    let wanted = call.text(1)?.to_lowercase();
    let known = Columns::of(call, &rows)?;
    let mut columns = Vec::with_capacity(call.count());
    for index in 2..call.count() {
        let argument = call.argument(index)?;
        let column = column(argument)?;
        // In Python, a text can be the name of a column that no row has.
        if !matches!(argument.kind, ExprKind::Literal(_)) {
            known.check(call, column)?;
        }
        columns.push(column);
    }
    let mut found = Vec::new();
    for row in rows.iter() {
        call.spend(1)?;
        let mut is_there = false;
        for column in &columns {
            let Some(value) = cell(row, column) else {
                continue;
            };
            let text = value.to_text().to_lowercase();
            call.spend(text.len() + 1)?;
            if text.contains(&wanted) {
                is_there = true;
                break;
            }
        }
        if is_there {
            found.push(call.keep(Cow::Borrowed(row))?);
        }
    }
    give(Value::Table(found))
}

/// `Sequence(rows, start, step)`.
fn sequence(call: Call<'_>) -> Evaluated<'_> {
    let count = call.size(0)?;
    if count > MAX_SEQUENCE {
        return Err(call.fail(format!("'Sequence' gives at most {MAX_SEQUENCE} rows")));
    }
    call.reserve(count)?;
    let mut next = if call.count() > 1 {
        call.number(1)?
    } else {
        Number::from(1)
    };
    let step = if call.count() > 2 {
        call.number(2)?
    } else {
        Number::from(1)
    };
    let mut rows = Vec::with_capacity(count);
    for place in 0..count {
        if place > 0 {
            next = next
                .calculate(Operation::Add, step)
                .ok_or_else(|| call.fail("The numbers are too large"))?;
        }
        rows.push(Value::Number(next));
    }
    give(Value::Table(rows))
}

/// Makes a table of records and of the rows of other tables.
fn table(call: Call<'_>) -> Evaluated<'_> {
    let mut rows = Vec::new();
    for index in 0..call.count() {
        match call.owned(index)? {
            Value::Blank => {}
            Value::Table(more) => rows.extend(more),
            row @ Value::Record(_) => rows.push(row),
            value => {
                return Err(call.fail(format!(
                    "There is {}, but a record or a table is necessary",
                    value.kind()
                )));
            }
        }
    }
    give(Value::Table(rows))
}
