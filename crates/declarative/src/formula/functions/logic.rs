//! Conditions and missing values.

use std::borrow::Cow;

use super::call::{Call, give};
use super::{ANY, Form, Function};
use crate::formula::eval::Evaluated;
use crate::formula::format;
use crate::value::Value;

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("And", 0, ANY, |call| all(call, true)),
    Function::new("Blank", 0, 0, |_| give(Value::Blank)),
    Function::new("Coalesce", 1, ANY, coalesce),
    Function::new("If", 2, ANY, if_),
    Function::new("IsBlank", 1, 1, |call| give(is_blank(&*call.value(0)?))),
    Function::new("IsEmpty", 1, 1, |call| give(call.rows(0)?.is_empty())),
    Function::new("IsNumeric", 1, 1, |call| {
        let value = call.value(0)?;
        call.context.read(&value, call.at)?;
        give(match &*value {
            Value::Number(_) => true,
            Value::Text(text) => format::read_number(text, format::AMERICAN).is_some(),
            _ => false,
        })
    }),
    // `Not x` and `Not(x)` are the same operator for the parser, so there is no function here.
    Function::new("Or", 0, ANY, |call| all(call, false)),
    Function::new("Switch", 3, ANY, switch),
    Function::new("With", 2, 2, with).form(Form::Rows),
];

pub(super) fn is_blank(value: &Value) -> bool {
    match value {
        Value::Blank => true,
        Value::Text(text) => text.is_empty(),
        _ => false,
    }
}

/// `And` for true, `Or` for false: it stops at the first argument that decides.
fn all(call: Call<'_>, wanted: bool) -> Evaluated<'_> {
    for index in 0..call.count() {
        if call.boolean(index)? != wanted {
            return give(!wanted);
        }
    }
    give(wanted)
}

/// The first value that is there.
fn coalesce(call: Call<'_>) -> Evaluated<'_> {
    for index in 0..call.count() {
        let value = call.value(index)?;
        if !is_blank(&value) {
            return Ok(value);
        }
    }
    give(Value::Blank)
}

/// `If(condition, result, condition, result, ..., other result)`.
fn if_(call: Call<'_>) -> Evaluated<'_> {
    let mut index = 0;
    while index + 1 < call.count() {
        if call.boolean(index)? {
            return call.value(index + 1);
        }
        index += 2;
    }
    otherwise(call, index)
}

fn otherwise(call: Call<'_>, index: usize) -> Evaluated<'_> {
    if index < call.count() {
        call.value(index)
    } else {
        give(Value::Blank)
    }
}

/// `Switch(value, match, result, match, result, ..., other result)`.
fn switch(call: Call<'_>) -> Evaluated<'_> {
    let value = call.value(0)?;
    let mut index = 1;
    while index + 1 < call.count() {
        let wanted = call.value(index)?;
        if call.equal(&value, &wanted)? {
            return call.value(index + 1);
        }
        index += 2;
    }
    otherwise(call, index)
}

/// The fields of the record are names in the second argument.
fn with(call: Call<'_>) -> Evaluated<'_> {
    let record = call.value(0)?;
    if record.as_record().is_none() {
        return Err(call.fail(format!(
            "There is {}, but a record is necessary",
            record.kind()
        )));
    }
    call.in_row(&record, |call| call.owned(1)).map(Cow::Owned)
}
