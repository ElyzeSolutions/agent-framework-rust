//! Errors as values: what makes one, and what does something else instead.

use std::borrow::Cow;

use super::call::{Call, give};
use super::logic::is_blank;
use super::{ANY, Function};
use crate::formula::error::{FormulaError, FormulaErrorKind, Report, code};
use crate::formula::eval::Evaluated;
use crate::formula::syntax::{Expr, ExprKind};
use crate::value::{Record, Value};

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("Error", 1, 1, error),
    Function::new("IfError", 2, ANY, if_error),
    Function::new("IsBlankOrError", 1, 1, |call| {
        give(caught(call, 0)?.map_or(true, |value| is_blank(&value)))
    }),
    Function::new("IsError", 1, 1, |call| give(caught(call, 0)?.is_err())),
];

/// The value of an argument, or its error. Only a wrong value is an error here. A formula that is too large stops always.
fn caught(
    call: Call<'_>,
    index: usize,
) -> Result<Result<Cow<'_, Value>, FormulaError>, FormulaError> {
    match call.value(index) {
        Err(error) if error.kind() != FormulaErrorKind::Value => Err(error),
        result => Ok(result),
    }
}

/// `IfError(value, replacement, value, replacement, ..., result)`. A replacement can read `FirstError` and `AllErrors`.
fn if_error(call: Call<'_>) -> Evaluated<'_> {
    let mut index = 0;
    let mut last = Cow::Owned(Value::Blank);
    while index + 1 < call.count() {
        last = match caught(call, index)? {
            Ok(value) => value,
            Err(error) => {
                let names = names(call, &error)?;
                let value = call.with_names(names, |call| call.owned(index + 1));
                return value.map(Cow::Owned);
            }
        };
        index += 2;
    }
    if index < call.count() {
        call.value(index)
    } else {
        Ok(last)
    }
}

/// What a replacement can read.
fn names(call: Call<'_>, error: &FormulaError) -> Result<Record, FormulaError> {
    let mut all = Vec::new();
    for report in error.reports() {
        call.reserve(12)?;
        call.spend(2 * report.message.len())?;
        let record = Record::new()
            .with("Kind", report.code)
            .with("Message", report.message.as_str())
            .with("Source", Value::Blank)
            .with("Observed", Value::Blank)
            .with("Details", Value::Blank);
        all.push(Value::Record(record));
    }
    let first = all.first().cloned().unwrap_or_default();
    Ok(Record::new()
        .with("FirstError", first)
        .with("AllErrors", Value::Table(all)))
}

/// True for a text that is a part of the formula. Every other one can have a value of the state.
fn is_fixed(message: &Expr) -> bool {
    match &message.kind {
        ExprKind::Literal(_) => true,
        ExprKind::Record(fields) => {
            let mut messages = fields.iter().filter(|(name, _)| name == "Message");
            messages.all(|(_, message)| is_fixed(message))
        }
        ExprKind::Table(items) => items.iter().all(is_fixed),
        _ => false,
    }
}

/// `Error("text")`, `Error({Kind: ErrorKind.Custom, Message: "text"})`, or a table of such records.
fn error(call: Call<'_>) -> Evaluated<'_> {
    let value = call.value(0)?;
    let is_private = !is_fixed(call.argument(0)?);
    let mut reports = match &*value {
        Value::Text(message) => vec![Report {
            code: code::CUSTOM,
            message: message.clone(),
            is_private,
        }],
        Value::Table(rows) => {
            let rows = rows.iter().map(|row| report(call, row, is_private));
            rows.collect::<Result<_, _>>()?
        }
        value => vec![report(call, value, is_private)?],
    }
    .into_iter();
    let first = reports
        .next()
        .ok_or_else(|| call.fail("'Error' needs at least one error"))?;
    Err(FormulaError::custom(call.at, first, reports.collect()))
}

fn report(call: Call<'_>, value: &Value, is_private: bool) -> Result<Report, FormulaError> {
    call.reserve(1)?;
    let kind = value.get("Kind").filter(|kind| !kind.is_blank());
    let kind = kind.ok_or_else(|| call.fail("'Error' needs a text, or a record with a 'Kind'"))?;
    let kind = call.context.to_number(kind, call.at)?.truncated();
    let code = kind.ok_or_else(|| call.fail("The kind of the error is too large"))?;
    let message = match value.get("Message") {
        None | Some(Value::Blank) => usual_message(code),
        Some(message) => {
            let message = Cow::Borrowed(message);
            crate::formula::eval::to_text(message, call.at)?.into_owned()
        }
    };
    call.spend(message.len())?;
    Ok(Report {
        code,
        message,
        is_private,
    })
}

/// The message of `PowerFx` for an error without an own one.
fn usual_message(code: i64) -> String {
    let text = match code {
        0 => "System no error",
        1 | 12 | 26 => "System error",
        2 => "Missing required field",
        3 => "Create record permission denied",
        4 => "Update record permission denied",
        5 => "Delete record permission denied",
        6 => "Record update conflict, refresh record and reapply your change",
        7 => "Record could not be found",
        8 => "Validation error",
        9 => "Column is generated by the server and cannot be modified",
        10 => "Column is read-only",
        11 => "Record is invalid",
        13 => "Division by zero",
        14 => "Bad language code or invalid value",
        15 => "Syntax error in regular expression",
        16 => "Invalid function usage",
        17 => "File not found",
        18 => "System analysis error",
        19 => "Read record permission denied",
        20 => "Operation not supported by this player or device",
        21 => "Insufficient memory or device storage",
        22 => "Storage quota exceeded",
        23 => "Network error",
        24 => "Numeric error",
        25 => "Invalid argument",
        27 => "Not applicable",
        28 => "Timeout error",
        29 => "Online service connection not available",
        30 => "Invalid JSON format",
        1000 => "Custom error",
        1001.. => return format!("Custom error ({code})"),
        _ => return format!("Reserved error ({code})"),
    };
    text.to_owned()
}
