//! The actions that change a table.

use std::collections::HashSet;

use agent_framework_core::types::Result;

use super::Work;
use super::fields::Fields;
use super::term::Term;
use crate::state::WorkflowState;
use crate::value::{Record, Same, Value};

/// What to do. Both actions, and the forms of .NET, lead here.
enum Change {
    /// Adds a row at the end, or before the row with this number.
    Add {
        row: Term,
        index: Option<Term>,
    },
    /// Removes the first equal row, or all rows with the same key.
    Remove {
        row: Term,
        key: Option<String>,
    },
    /// Removes each row of a table of rows. Another value changes nothing.
    RemoveAll {
        rows: Term,
    },
    RemoveAt {
        index: Term,
    },
    Clear,
    Replace {
        row: Term,
        index: Term,
    },
    /// Replaces the row with the same key. Without one it can add the row.
    Match {
        row: Term,
        key: String,
        adds: bool,
    },
    /// Takes the first or the last row out.
    Take {
        last: bool,
    },
}

struct Edit {
    table: String,
    change: Change,
    /// The variable for the changed row.
    result: Option<String>,
}

/// `EditTable`: `operation` is `add`, `insert`, `remove`, `clear`, `set` or `update`, with `value` and `index`.
///
/// The form of .NET has `itemsVariable` and `changeType`: `Add`, `Remove`, `Clear`, `TakeFirst` or `TakeLast`.
pub(super) fn edit(fields: Fields<'_>) -> Result<Work> {
    if let Some(change) = fields.text("changeType") {
        let result = fields.variable("resultVariable")?;
        return work(fields, change_of(fields, change)?, result);
    }
    let operation = operation(fields);
    let row = || fields.term_or_blank("value");
    let index = fields.term("index");
    let change = match (operation.as_str(), index) {
        ("add" | "insert", index) => Change::Add { row: row(), index },
        ("remove", None) => Change::Remove {
            row: row(),
            key: None,
        },
        ("remove", Some(index)) => match fields.term("value") {
            Some(row) => Change::Remove { row, key: None },
            None => Change::RemoveAt { index },
        },
        ("clear", _) => Change::Clear,
        ("set" | "update", Some(index)) => Change::Replace { row: row(), index },
        ("set" | "update", None) => {
            return Err(fields.error(format!("the operation '{operation}' needs an 'index'")));
        }
        _ => return Err(unknown(fields, &operation)),
    };
    work(fields, change, None)
}

/// `EditTableV2`: `operation` is `add`, `remove`, `clear`, `addOrUpdate` or `update`, with `item`, and `key` or `index`.
///
/// The form of .NET has `itemsVariable` and `changeType` with a `kind`, for example `AddItemOperation`.
pub(super) fn edit_records(fields: Fields<'_>) -> Result<Work> {
    if let Some(change) = fields.inner("changeType") {
        let kind = change.text("kind").unwrap_or_default();
        let kind = kind.strip_suffix("Operation").unwrap_or(kind);
        let name = match kind {
            "ClearItems" => "Clear",
            "AddItem" => "Add",
            "RemoveItem" => "Remove",
            "TakeFirstItem" => "TakeFirst",
            "TakeLastItem" => "TakeLast",
            other => other,
        };
        let result = change.variable("resultVariable")?;
        return work(fields, change_of(change, name)?, result);
    }
    let operation = operation(fields);
    let row = match fields.term("item") {
        Some(item) => Some(item),
        None => fields.term("value"),
    };
    let key = fields.text("key").map(str::to_owned);
    let index = fields.term("index");
    let blank = Term::Fixed(Value::Blank);
    let change = match (operation.as_str(), row, index, key) {
        ("add", row, index, _) => Change::Add {
            row: row.unwrap_or(blank),
            index,
        },
        ("remove", None, Some(index), _) => Change::RemoveAt { index },
        ("remove", Some(row), _, key) => Change::Remove { row, key },
        ("clear", ..) => Change::Clear,
        ("addorupdate", row, _, None) => Change::Add {
            row: row.unwrap_or(blank),
            index: None,
        },
        ("addorupdate", row, _, Some(key)) => Change::Match {
            row: row.unwrap_or(blank),
            key,
            adds: true,
        },
        ("update", row, Some(index), _) => Change::Replace {
            row: row.unwrap_or(blank),
            index,
        },
        ("update", row, None, Some(key)) => Change::Match {
            row: row.unwrap_or(blank),
            key,
            adds: false,
        },
        ("update" | "remove", ..) => {
            let text = format!("the operation '{operation}' needs a 'key' or an 'index'");
            return Err(fields.error(text));
        }
        _ => return Err(unknown(fields, &operation)),
    };
    work(fields, change, None)
}

fn operation(fields: Fields<'_>) -> String {
    fields.text("operation").unwrap_or("add").to_lowercase()
}

fn unknown(fields: Fields<'_>, name: &str) -> agent_framework_core::types::Error {
    fields.error(format!("the operation '{name}' is not supported"))
}

fn change_of(fields: Fields<'_>, name: &str) -> Result<Change> {
    let value = || {
        let value = fields.term("value");
        value.ok_or_else(|| fields.error(format!("the change '{name}' needs a 'value'")))
    };
    Ok(match name.to_lowercase().as_str() {
        "add" => Change::Add {
            row: value()?,
            index: None,
        },
        "remove" => Change::RemoveAll { rows: value()? },
        "clear" => Change::Clear,
        "takefirst" => Change::Take { last: false },
        "takelast" => Change::Take { last: true },
        _ => return Err(unknown(fields, name)),
    })
}

fn work(fields: Fields<'_>, change: Change, result: Option<String>) -> Result<Work> {
    let table = fields.target(&["table", "itemsVariable", "variable", "path"])?;
    let edit = Edit {
        table,
        change,
        result,
    };
    Ok(Box::new(move |call| edit.apply(&mut call.state)))
}

impl Edit {
    fn apply(&self, state: &mut WorkflowState) -> Result<()> {
        let mut rows = match state.get(&self.table) {
            None | Some(Value::Blank) => Vec::new(),
            Some(Value::Table(rows)) => rows.clone(),
            Some(value) => vec![value.clone()],
        };
        let changed = self.change.apply(&mut rows, state)?;
        let Some(changed) = changed else {
            return Ok(());
        };
        state.set(&self.table, Value::Table(rows))?;
        match &self.result {
            Some(result) => state.set(result, changed),
            None => Ok(()),
        }
    }
}

impl Change {
    /// Changes the rows and gives the value for the result: the row that it added or took. Nothing: no variable changes.
    fn apply(&self, rows: &mut Vec<Value>, state: &WorkflowState) -> Result<Option<Value>> {
        match self {
            Self::Add { row, index } => {
                let row = row.value(state)?;
                let at = match index {
                    Some(index) => position(index, state)?,
                    None => None,
                };
                rows.insert(place(at, rows.len()), row.clone());
                return Ok(Some(row));
            }
            Self::Remove { row, key } => {
                let row = row.value(state)?;
                match key {
                    Some(key) if row.as_record().is_some() => {
                        let wanted = row.get(key).unwrap_or(&Value::Blank);
                        rows.retain(|row| !has(row, key, wanted));
                    }
                    _ => {
                        if let Some(index) = rows.iter().position(|one| *one == row) {
                            rows.remove(index);
                        }
                    }
                }
            }
            Self::RemoveAll { rows: unwanted } => {
                let Value::Table(unwanted) = unwanted.value(state)? else {
                    return Ok(None);
                };
                let unwanted: HashSet<_> = unwanted.iter().map(Same).collect();
                rows.retain(|row| !unwanted.contains(&Same(row)));
                return Ok(Some(Record::new().into()));
            }
            Self::RemoveAt { index } => {
                if let Some(index) = known(index, rows.len(), state)? {
                    rows.remove(index);
                }
            }
            Self::Clear => rows.clear(),
            Self::Replace { row, index } => {
                let row = row.value(state)?;
                if let Some(index) = known(index, rows.len(), state)?
                    && let Some(place) = rows.get_mut(index)
                {
                    *place = row;
                }
            }
            Self::Match { row, key, adds } => {
                let row = row.value(state)?;
                let wanted = row.get(key).unwrap_or(&Value::Blank);
                let found = rows
                    .iter_mut()
                    .find(|one| row.as_record().is_some() && has(one, key, wanted));
                match found {
                    Some(place) => *place = row,
                    None if *adds => rows.push(row),
                    None => {}
                }
            }
            Self::Take { last } => {
                let row = match (rows.len().checked_sub(1), last) {
                    (None, _) => return Ok(Some(Value::Blank)),
                    (Some(end), true) => rows.remove(end),
                    (Some(_), false) => rows.remove(0),
                };
                return Ok(Some(row));
            }
        }
        Ok(Some(Value::Blank))
    }
}

/// True when the row is a record with this value under the key. A record without the key has a blank one.
fn has(row: &Value, key: &str, value: &Value) -> bool {
    let record = row.as_record();
    record.is_some_and(|record| record.get(key).unwrap_or(&Value::Blank) == value)
}

/// The number that the author gave. A number in a text counts, too.
fn position(index: &Term, state: &WorkflowState) -> Result<Option<i64>> {
    let value = index.value(state)?;
    let number = match &value {
        Value::Blank => return Ok(None),
        Value::Number(number) => number.truncated(),
        Value::Text(text) => text.trim().parse().ok(),
        _ => None,
    };
    number.map(Some).ok_or_else(|| {
        super::invalid(format!(
            "The index of a row must be a whole number, but it is {}",
            value.kind()
        ))
    })
}

/// Where a new row goes: a negative number counts from the end, and a number outside of the table means its start or its end.
fn place(at: Option<i64>, len: usize) -> usize {
    match at {
        None => len,
        Some(at) => match usize::try_from(at) {
            Ok(at) => at.min(len),
            Err(_) => len.saturating_sub(usize::try_from(at.unsigned_abs()).unwrap_or(len)),
        },
    }
}

/// The index of a row that exists.
fn known(index: &Term, len: usize, state: &WorkflowState) -> Result<Option<usize>> {
    let at = position(index, state)?.and_then(|at| usize::try_from(at).ok());
    Ok(at.filter(|at| *at < len))
}
