//! Changes the columns of a table or of one record. A row that is no record has only the column `Value`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use super::call::{Call, cell, column, give};
use super::{ANY, Form, Function};
use crate::formula::error::FormulaError;
use crate::formula::eval::Evaluated;
use crate::value::{Record, Value};

type Found<T> = Result<T, FormulaError>;

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("AddColumns", 3, ANY, add).form(Form::Pairs),
    Function::new("Column", 2, 2, |call| {
        let (record, name) = (call.value(0)?, call.text(1)?);
        check_record(call, &record)?;
        let value = record.get(&name).unwrap_or(&Value::Blank);
        call.keep(Cow::Borrowed(value)).map(Cow::Owned)
    }),
    Function::new("ColumnNames", 1, 1, |call| {
        let record = call.value(0)?;
        check_record(call, &record)?;
        if record.is_blank() {
            return Ok(record);
        }
        let names = record.as_record().into_iter().flat_map(Record::iter);
        let names = names.map(|(name, _)| {
            call.reserve(1)?;
            call.spend(name.len())?;
            Ok(Value::from(name))
        });
        give(Value::Table(names.collect::<Found<_>>()?))
    }),
    Function::new("DropColumns", 2, ANY, drop),
    Function::new("Patch", 2, ANY, patch),
    Function::new("RenameColumns", 3, ANY, rename).form(Form::Pairs),
    Function::new("ShowColumns", 2, ANY, show),
];

/// Blank is a record without fields.
fn check_record(call: Call<'_>, value: &Value) -> Found<()> {
    if value.is_blank() || value.as_record().is_some() {
        return Ok(());
    }
    let kind = value.kind();
    Err(call.fail(format!("There is {kind}, but a record is necessary")))
}

/// What a function changes: the rows of a table, or one record.
struct Source<'v> {
    rows: Cow<'v, [Value]>,
    is_record: bool,
}

impl<'v> Source<'v> {
    fn read(call: Call<'v>) -> Found<Self> {
        let first = call.value(0)?;
        let is_record = first.as_record().is_some();
        let rows = if is_record {
            Cow::Owned(vec![call.keep(first)?])
        } else {
            call.rows_of(first)?
        };
        Ok(Self { rows, is_record })
    }

    /// The table again, or the one record.
    fn finish<'s, 'r>(&'s self, edit: impl Fn(&'s Value) -> Found<Value>) -> Evaluated<'r> {
        let mut rows = self.rows.iter().map(edit).collect::<Found<Vec<_>>>()?;
        Ok(Cow::Owned(if self.is_record {
            rows.pop().unwrap_or_default()
        } else {
            Value::Table(rows)
        }))
    }
}

/// The columns that at least one row has.
pub(super) struct Columns<'r> {
    names: HashSet<&'r str>,
    /// Nobody knows the columns of a table without rows.
    is_empty: bool,
}

impl<'r> Columns<'r> {
    pub(super) fn of(call: Call<'_>, rows: &'r [Value]) -> Found<Self> {
        let mut names = HashSet::new();
        for row in rows {
            let fields = fields(row);
            call.spend(1 + fields.len())?;
            names.extend(fields.into_iter().map(|(name, _)| name));
        }
        let is_empty = rows.is_empty();
        Ok(Self { names, is_empty })
    }

    pub(super) fn check(&self, call: Call<'_>, name: &str) -> Found<()> {
        if self.is_empty || self.names.contains(name) {
            return Ok(());
        }
        Err(call.fail(format!("There is no column '{name}'")))
    }

    /// Adds a column that must be new.
    pub(super) fn add(&mut self, call: Call<'_>, name: &'r str) -> Found<()> {
        if self.names.insert(name) {
            return Ok(());
        }
        Err(call.fail(format!("The column '{name}' is there two times")))
    }
}

fn fields(row: &Value) -> Vec<(&str, &Value)> {
    match row {
        Value::Record(record) => record.iter().collect(),
        value => vec![("Value", value)],
    }
}

/// Puts a value into a new record.
pub(super) fn put(call: Call<'_>, record: &mut Record, name: &str, value: Value) -> Found<()> {
    call.reserve(1)?;
    call.spend(name.len())?;
    record.insert(name, value);
    Ok(())
}

/// `AddColumns(table, name, formula, name, formula, ...)`. A formula sees only the columns from before.
fn add(call: Call<'_>) -> Evaluated<'_> {
    let source = Source::read(call)?;
    let mut columns = Columns::of(call, &source.rows)?;
    let mut added = Vec::new();
    for index in (1..call.count()).step_by(2) {
        let name = column(call.argument(index)?)?;
        columns.add(call, name)?;
        added.push((name, index + 1));
    }
    source.finish(|row| {
        let mut result = same(call, row, Some)?;
        for (name, index) in &added {
            let value = call.in_row(row, |call| call.owned(*index))?;
            put(call, &mut result, name, value)?;
        }
        Ok(result.into())
    })
}

/// Copies the fields. The function gives the new name of each one, or nothing for a field that goes away.
fn same<'n>(
    call: Call<'_>,
    row: &'n Value,
    name_of: impl Fn(&'n str) -> Option<&'n str>,
) -> Found<Record> {
    let mut result = Record::new();
    call.reserve(1)?;
    for (name, value) in fields(row) {
        call.spend(1)?;
        if let Some(name) = name_of(name) {
            let value = call.keep(Cow::Borrowed(value))?;
            put(call, &mut result, name, value)?;
        }
    }
    Ok(result)
}

/// The names of the arguments after the first one. Each is a known column, and is there only one time.
fn names<'v>(call: Call<'v>, columns: &Columns<'_>) -> Found<Vec<&'v str>> {
    let mut known = HashSet::new();
    let mut names = Vec::new();
    for index in 1..call.count() {
        let name = column(call.argument(index)?)?;
        columns.check(call, name)?;
        if !known.insert(name) {
            return Err(call.fail(format!("The column '{name}' is there two times")));
        }
        names.push(name);
    }
    Ok(names)
}

fn drop(call: Call<'_>) -> Evaluated<'_> {
    let source = Source::read(call)?;
    let names = names(call, &Columns::of(call, &source.rows)?)?;
    let names: HashSet<&str> = names.into_iter().collect();
    source.finish(|row| {
        let result = same(call, row, |name| (!names.contains(name)).then_some(name));
        result.map(Value::Record)
    })
}

/// Keeps only these columns, in this order. A row without one of them gets a blank value.
fn show(call: Call<'_>) -> Evaluated<'_> {
    let source = Source::read(call)?;
    let names = names(call, &Columns::of(call, &source.rows)?)?;
    source.finish(|row| {
        if row.as_record().is_none() {
            return call.keep(Cow::Borrowed(row));
        }
        call.reserve(1)?;
        let mut result = Record::new();
        for name in &names {
            let value = cell(row, name).unwrap_or(&Value::Blank);
            let value = call.keep(Cow::Borrowed(value))?;
            put(call, &mut result, name, value)?;
        }
        Ok(result.into())
    })
}

/// `RenameColumns(table, old name, new name, ...)`. All old names are the ones from before.
fn rename(call: Call<'_>) -> Evaluated<'_> {
    let source = Source::read(call)?;
    let columns = Columns::of(call, &source.rows)?;
    let mut all = columns.names.clone();
    let mut renamed = HashMap::new();
    for index in (1..call.count()).step_by(2) {
        let old = column(call.argument(index)?)?;
        let new = column(call.argument(index + 1)?)?;
        columns.check(call, old)?;
        if (old != new && !all.insert(new)) || renamed.insert(old, new).is_some() {
            return Err(call.fail("A column gets two names, or two columns get the same name"));
        }
    }
    source.finish(|row| {
        let result = same(call, row, |name| {
            Some(renamed.get(name).copied().unwrap_or(name))
        });
        result.map(Value::Record)
    })
}

/// The fields of all records together. The last one wins. A table of a data source, which `PowerFx` can also change, does not exist here.
fn patch(call: Call<'_>) -> Evaluated<'_> {
    let mut result: Option<Record> = None;
    for index in 0..call.count() {
        let value = call.owned(index)?;
        check_record(call, &value)?;
        let Value::Record(change) = value else {
            continue;
        };
        match &mut result {
            None => result = Some(change),
            Some(result) => {
                for (name, value) in change {
                    put(call, result, &name, value)?;
                }
            }
        }
    }
    give(result.map_or(Value::Blank, Value::Record))
}
