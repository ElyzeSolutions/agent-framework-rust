//! Puts the rows of a table with the same values together.

use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::Entry;

use super::call::{Call, cell, column, give};
use super::columns::{Columns, put};
use super::{ANY, Form, Function};
use crate::formula::error::FormulaError;
use crate::formula::eval::{BLANK, Evaluated};
use crate::formula::syntax::ExprKind;
use crate::value::{Record, Same, Value};

pub(super) const FUNCTIONS: &[Function] =
    &[Function::new("Summarize", 2, ANY, summarize).form(Form::Groups)];

/// `Summarize(table, column, ..., formula As name, ...)`: one row for each group. A formula sees its rows as `ThisGroup`.
fn summarize(call: Call<'_>) -> Evaluated<'_> {
    let rows = call.rows(0)?;
    let known = Columns::of(call, &rows)?;
    let mut results = Columns::of(call, &[])?;
    let (mut columns, mut formulas) = (Vec::new(), Vec::new());
    for index in 1..call.count() {
        let argument = call.argument(index)?;
        if let ExprKind::As(formula, name) = &argument.kind {
            results.add(call, name)?;
            formulas.push((name.as_str(), &**formula));
        } else {
            let name = column(argument)?;
            known.check(call, name)?;
            results.add(call, name)?;
            columns.push(name);
        }
    }
    if columns.is_empty() {
        return Err(call.fail("'Summarize' needs at least one column for the groups"));
    }
    let mut groups = Vec::new();
    for group in find_groups(call, &rows, &columns)? {
        call.reserve(1)?;
        let mut result = Record::new();
        for name in &columns {
            let first = group.first().and_then(|row| cell(row, name));
            let value = call.keep(Cow::Borrowed(first.unwrap_or(&BLANK)))?;
            put(call, &mut result, name, value)?;
        }
        if !formulas.is_empty() {
            let rows = group.iter().map(|row| call.keep(Cow::Borrowed(*row)));
            let rows: Vec<_> = rows.collect::<Result<_, _>>()?;
            let names = Record::new().with("ThisGroup", Value::Table(rows));
            call.with_names(names, |inner| {
                for (name, formula) in &formulas {
                    let value = inner.context.owned(formula)?;
                    check(call, &value)?;
                    put(call, &mut result, name, value)?;
                }
                Ok::<_, FormulaError>(())
            })?;
        }
        groups.push(Value::Record(result));
    }
    give(Value::Table(groups))
}

fn check(call: Call<'_>, value: &Value) -> Result<(), FormulaError> {
    if matches!(value, Value::Record(_) | Value::Table(_)) {
        let kind = value.kind();
        return Err(call.fail(format!("A column of 'Summarize' cannot have {kind}")));
    }
    Ok(())
}

/// The rows with the same values in these columns, in the order of the first row of each group.
fn find_groups<'r>(
    call: Call<'_>,
    rows: &'r [Value],
    columns: &[&str],
) -> Result<Vec<Vec<&'r Value>>, FormulaError> {
    let mut places = HashMap::new();
    let mut groups: Vec<Vec<&Value>> = Vec::new();
    for row in rows {
        call.reserve(1 + columns.len())?;
        let mut key = Vec::with_capacity(columns.len());
        for name in columns {
            let value = cell(row, name).unwrap_or(&BLANK);
            check(call, value)?;
            call.context.read(value, call.at)?;
            key.push(Same(value));
        }
        match places.entry(key) {
            Entry::Vacant(place) => {
                place.insert(groups.len());
                groups.push(vec![row]);
            }
            Entry::Occupied(place) => {
                if let Some(group) = groups.get_mut(*place.get()) {
                    group.push(row);
                }
            }
        }
    }
    Ok(groups)
}
