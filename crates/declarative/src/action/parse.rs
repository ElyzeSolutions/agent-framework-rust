//! `ParseValue`: makes a value of another kind.

use agent_framework_core::types::Result;

use super::Work;
use super::fields::Fields;
use super::shape::Shape;
use crate::value::{Number, Record, Value, moment};

enum Kind {
    Text,
    Number,
    Boolean,
    Record,
    Table,
    Date,
    DateTime,
    Duration,
    /// A record or a table whose fields the definition lists.
    Shape(Shape),
}

/// Evaluates `value`, makes it a `valueType` and keeps it. Without a type it keeps the value as it is.
pub(super) fn parse(fields: Fields<'_>) -> Result<Work> {
    let path = fields.target(&["variable", "path"])?;
    let Some(value) = fields.term("value") else {
        // Python leaves the variable alone when the definition gives no value.
        return Ok(Box::new(|_| Ok(())));
    };
    let kind = fields.get("valueType").map(|kind| read_kind(fields, kind));
    let kind = kind.transpose()?;
    Ok(Box::new(move |call| {
        let value = value.value(&call.state)?;
        let value = match &kind {
            Some(kind) => convert(value, kind)?,
            None => value,
        };
        call.state.set(&path, value)
    }))
}

/// The kind of a name, or of a record with `kind`.
fn read_kind(fields: Fields<'_>, kind: &Value) -> Result<Kind> {
    if let Some(shape) = Shape::read(fields, kind)? {
        return Ok(Kind::Shape(shape));
    }
    let name = kind.get("kind").unwrap_or(kind);
    let name = name.as_text().unwrap_or_default();
    Ok(match name.to_lowercase().as_str() {
        "string" | "text" => Kind::Text,
        "number" | "int" | "integer" | "float" | "decimal" => Kind::Number,
        "boolean" | "bool" => Kind::Boolean,
        "object" | "record" => Kind::Record,
        "array" | "table" | "list" => Kind::Table,
        "date" => Kind::Date,
        "datetime" => Kind::DateTime,
        "time" | "duration" => Kind::Duration,
        _ => return Err(fields.error(format!("the value type '{name}' is not supported"))),
    })
}

fn convert(value: Value, kind: &Kind) -> Result<Value> {
    Ok(match (kind, value) {
        (Kind::Text, value) => value.to_text().into_owned().into(),
        (Kind::Number, value @ Value::Number(_))
        | (Kind::Boolean, value @ Value::Boolean(_))
        | (Kind::Record, value @ Value::Record(_))
        | (Kind::Table, value @ Value::Table(_)) => value,
        (Kind::Number, Value::Boolean(value)) => i32::from(value).into(),
        (Kind::Number, value) => {
            let number = value.as_text().and_then(Number::parse);
            number.map_or_else(|| 0.into(), Value::Number)
        }
        (Kind::Boolean, Value::Text(text)) => {
            let yes = ["true", "yes", "1", "on"];
            yes.contains(&text.to_lowercase().as_str()).into()
        }
        (Kind::Boolean, value) => value.is_truthy().into(),
        (Kind::Record, Value::Blank) => Record::new().into(),
        (Kind::Record, value) => match from_json(value) {
            value @ Value::Record(_) => value,
            value => Record::new().with("value", value).into(),
        },
        (Kind::Table, Value::Blank) => Value::Table(Vec::new()),
        (Kind::Table, value) => match from_json(value) {
            value @ Value::Table(_) => value,
            value => Value::Table(vec![value]),
        },
        (_, Value::Blank) => Value::Blank,
        (Kind::Date, value) => moment_of(&value, "date", moment::date)?,
        (Kind::DateTime, value) => moment_of(&value, "date with a time", moment::date_time)?,
        (Kind::Duration, value) => moment_of(&value, "duration", moment::duration)?,
        (Kind::Shape(shape), value) => shape.fit(from_json(value))?,
    })
}

/// A date is a text of one form. The error does not show the value, because it can be a secret.
fn moment_of(value: &Value, name: &str, read: fn(&str) -> Option<String>) -> Result<Value> {
    let text = value.as_text().and_then(read);
    text.map(Value::from).ok_or_else(|| {
        let kind = value.kind();
        super::invalid(format!(
            "ParseValue needs a {name}, but it got {kind} that is none"
        ))
    })
}

/// The value of a JSON text. Another text stays a text.
fn from_json(value: Value) -> Value {
    let json = value.as_text().map(serde_json::from_str);
    match json {
        Some(Ok::<serde_json::Value, _>(json)) => json.into(),
        _ => value,
    }
}
