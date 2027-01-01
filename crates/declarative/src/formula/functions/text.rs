//! Texts. A place in a text counts characters from 1.

use std::borrow::Cow;

use super::call::{Call, give};
use super::{ANY, Form, Function, rows};
use crate::formula::error::FormulaError;
use crate::formula::eval::Evaluated;
use crate::formula::format;
use crate::formula::syntax::ExprKind;
use crate::value::{Number, Value};

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("Boolean", 1, 1, |call| {
        let value = call.value(0)?;
        if value.is_blank() {
            return Ok(value);
        }
        give(call.boolean(0)?)
    })
    .form(Form::Each),
    Function::new("Char", 1, 1, |call| {
        let code = u8::try_from(call.size(0)?).ok().filter(|code| *code > 0);
        let code = code.ok_or_else(|| call.fail("The number of a character is 1 to 255"))?;
        give(char::from(code).to_string())
    })
    .form(Form::Each),
    Function::new("Concat", 1, ANY, concat).form(Form::Rows),
    Function::new("Concatenate", 1, ANY, concatenate),
    Function::new("Decimal", 1, 2, |call| {
        let decimal = value(call)?.map(|number| {
            let number = number.to_decimal().map(Number::from_decimal);
            number.ok_or_else(|| call.fail("The number is too large"))
        });
        give(decimal.transpose()?.map_or(Value::Blank, Value::Number))
    }),
    Function::new("EndsWith", 2, 2, |call| {
        let (text, end) = (call.text(0)?.to_lowercase(), call.text(1)?.to_lowercase());
        give(text.ends_with(&end))
    }),
    Function::new("Find", 2, 3, find).form(Form::Each),
    Function::new("Float", 1, 2, |call| {
        let float = value(call)?.map(|number| Value::float(number.as_f64()));
        give(float.unwrap_or_default())
    }),
    Function::new("Language", 0, 0, |_| give("en-US")),
    Function::new("Left", 2, 2, |call| {
        let (text, count) = (call.text(0)?, call.size(1)?);
        give(text.chars().take(count).collect::<String>())
    })
    .form(Form::Each),
    Function::new("Len", 1, 1, |call| give(call.text(0)?.chars().count())).form(Form::Each),
    Function::new("Lower", 1, 1, |call| give(call.text(0)?.to_lowercase())),
    Function::new("Mid", 2, 3, |call| {
        let (text, start) = (call.text(0)?, start(&call, 1)?);
        let count = if call.count() > 2 {
            call.size(2)?
        } else {
            usize::MAX
        };
        give(text.chars().skip(start).take(count).collect::<String>())
    })
    .form(Form::Each),
    Function::new("Proper", 1, 1, |call| give(proper(&call.text(0)?))),
    Function::new("Replace", 4, 4, |call| {
        let (text, start, count) = (call.text(0)?, start(&call, 1)?, call.size(2)?);
        let mut result: String = text.chars().take(start).collect();
        result.push_str(&call.text(3)?);
        result.extend(text.chars().skip(start.saturating_add(count)));
        give(result)
    }),
    Function::new("Right", 2, 2, |call| {
        let (text, count) = (call.text(0)?, call.size(1)?);
        let all = text.chars().count();
        give(
            text.chars()
                .skip(all.saturating_sub(count))
                .collect::<String>(),
        )
    })
    .form(Form::Each),
    Function::new("Split", 2, 2, split),
    Function::new("StartsWith", 2, 2, |call| {
        let (text, start) = (call.text(0)?.to_lowercase(), call.text(1)?.to_lowercase());
        give(text.starts_with(&start))
    }),
    Function::new("Substitute", 3, 4, substitute).form(Form::Each),
    Function::new("Text", 1, 3, text),
    Function::new("Trim", 1, 1, |call| {
        let text = call.text(0)?;
        let words = text.split(' ').filter(|word| !word.is_empty());
        give(words.collect::<Vec<_>>().join(" "))
    }),
    Function::new("TrimEnds", 1, 1, |call| {
        give(call.text(0)?.trim_matches(' '))
    }),
    Function::new("Upper", 1, 1, |call| give(call.text(0)?.to_uppercase())),
    Function::new("Value", 1, 2, |call| {
        let value = value(call)?;
        give(value.map_or(Value::Blank, Value::Number))
    }),
];

/// `Text(value, format, language)`. A format is for a number and a date.
fn text(call: Call<'_>) -> Evaluated<'_> {
    let value = call.value(0)?;
    if call.count() == 1 {
        return if value.is_blank() {
            give(Value::Blank)
        } else {
            give(call.text_of(value, 0)?.into_owned())
        };
    }
    let (format, language) = (call.text(1)?, call.language(2)?);
    let is_wrong = match &*value {
        Value::Text(text) => format::of_iso(text, call.clock()).is_none(),
        value => !value.is_blank() && value.as_number().is_none(),
    };
    if is_wrong {
        return Err(call.fail(format!(
            "There is {}, but a format is for a number or a date",
            value.kind()
        )));
    }
    let number = call.context.operand(&value, call.at)?;
    let text = format::write(number, &format, language, call.clock());
    let text = text.map_err(|reason| call.fail(reason))?;
    call.spend(text.len())?;
    give(text)
}

/// The number of `Value` and its friends. None: there is nothing.
fn value(call: Call<'_>) -> Result<Option<Number>, FormulaError> {
    let language = call.language(1)?;
    let value = call.value(0)?;
    call.context.read(&value, call.at)?;
    Ok(match &*value {
        Value::Blank => None,
        Value::Text(text) if text.trim().is_empty() => None,
        Value::Text(text) => {
            let number = format::read_number(text, language);
            Some(number.ok_or_else(|| call.fail("The text is not a number"))?)
        }
        value => {
            let number = crate::formula::convert::number(value);
            Some(number.map_err(|reason| call.fail(reason))?.as_plain())
        }
    })
}

/// The characters before a place that counts from 1.
fn start(call: &Call<'_>, index: usize) -> Result<usize, FormulaError> {
    let place = call.size(index)?;
    place
        .checked_sub(1)
        .ok_or_else(|| call.fail("The first place of a text is 1"))
}

/// With a table, the text of each row and an optional text between them. Else it joins all arguments.
fn concat(call: Call<'_>) -> Evaluated<'_> {
    let first = call.value(0)?;
    if first.as_table().is_none() || call.count() == 1 {
        return join(call, Some(first));
    }
    if call.count() > 3 {
        return Err(call.fail("With a table, 'Concat' takes a formula and a separator"));
    }
    let rows = call.rows_of(first)?;
    let mut text = String::new();
    for (index, row) in rows.iter().enumerate() {
        let next = call.in_row(row, |call| {
            let mut next = if index > 0 && call.count() > 2 {
                call.text(2)?.into_owned()
            } else {
                String::new()
            };
            next.push_str(&call.text(1)?);
            Ok::<_, FormulaError>(next)
        })?;
        call.spend(1)?;
        text.push_str(&next);
    }
    give(text)
}

/// `Concatenate(text, text, ...)`. With a table it gives one text for each row.
fn concatenate(call: Call<'_>) -> Evaluated<'_> {
    let values = (0..call.count()).map(|index| match &call.argument(index)?.kind {
        ExprKind::QuotedName(name) => give(name.as_str()),
        _ => call.value(index),
    });
    let values: Vec<_> = values.collect::<Result<_, _>>()?;
    rows::for_each_row(call, &values, |call| join(call, None))
}

/// Joins the arguments. The rows of a table follow each other.
fn join<'v>(call: Call<'v>, mut first: Option<Cow<'v, Value>>) -> Evaluated<'v> {
    let mut text = String::new();
    for index in 0..call.count() {
        // Only the first argument can have its value already. It must not go to a later one.
        let known = first.take();
        // Some authors write a text in single quotes. That is a name for the parser.
        if call.given.is_none()
            && let ExprKind::QuotedName(name) = &call.argument(index)?.kind
        {
            text.push_str(name);
            continue;
        }
        let value = match known {
            Some(value) => value,
            None => call.value(index)?,
        };
        match &*value {
            Value::Table(rows) => {
                call.spend(rows.len())?;
                for row in rows {
                    text.push_str(&crate::formula::convert::single(row).to_text());
                }
            }
            value => text.push_str(&value.to_text()),
        }
        call.spend(text.len() / call.count().max(1))?;
    }
    call.spend(text.len())?;
    give(text)
}

/// Blank when the text is not there. Capital letters count.
fn find(call: Call<'_>) -> Evaluated<'_> {
    if call.value(0)?.is_blank() || call.value(1)?.is_blank() {
        return give(Value::Blank);
    }
    let (wanted, text) = (call.text(0)?, call.text(1)?);
    let skipped = if call.count() > 2 {
        start(&call, 2)?
    } else {
        0
    };
    let from = match text.char_indices().nth(skipped) {
        Some((byte, _)) => byte,
        None if skipped <= text.chars().count() => text.len(),
        None => return Err(call.fail("The start is after the end of the text")),
    };
    let (before, after) = text.split_at_checked(from).unwrap_or((&text, ""));
    let Some(place) = after.find(&*wanted) else {
        return give(Value::Blank);
    };
    let between = after.get(..place).unwrap_or_default();
    give(before.chars().count() + between.chars().count() + 1)
}

fn proper(text: &str) -> String {
    let mut is_inside = false;
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        if is_inside {
            result.extend(c.to_lowercase());
        } else {
            result.extend(c.to_uppercase());
        }
        is_inside = c.is_alphanumeric() || c == '\'';
    }
    result
}

fn split(call: Call<'_>) -> Evaluated<'_> {
    let (text, separator) = (call.text(0)?, call.text(1)?);
    call.reserve(text.matches(&*separator).count() + 1)?;
    let parts: Vec<Value> = if separator.is_empty() {
        text.chars().map(|c| c.to_string().into()).collect()
    } else {
        text.split(&*separator).map(Value::from).collect()
    };
    give(Value::Table(parts))
}

/// Replaces each place, or only one when there is a number.
fn substitute(call: Call<'_>) -> Evaluated<'_> {
    let (text, old, new) = (call.text(0)?, call.text(1)?, call.text(2)?);
    if old.is_empty() {
        return give(text.into_owned());
    }
    if call.count() < 4 {
        let places = text.matches(&*old).count();
        call.spend(places.saturating_mul(new.len()))?;
        return give(text.replace(&*old, &new));
    }
    let wanted = start(&call, 3)?;
    let Some((place, _)) = text.match_indices(&*old).nth(wanted) else {
        return give(text.into_owned());
    };
    call.spend(new.len())?;
    let (before, after) = text.split_at_checked(place).unwrap_or((&text, ""));
    let after = after.strip_prefix(&*old).unwrap_or(after);
    give(format!("{before}{new}{after}"))
}
