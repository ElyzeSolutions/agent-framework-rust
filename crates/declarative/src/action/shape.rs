//! Records and tables whose fields a definition lists: `{kind: Record, properties: {id: Number}}`.

use agent_framework_core::types::Result;

use super::fields::Fields;
use super::invalid;
use crate::value::{Record, Value, moment};

/// How deep a list of fields can go.
const DEEPEST: usize = 16;

/// What a value must be.
#[derive(Debug)]
pub(super) enum Shape {
    Any,
    Text,
    Number,
    Boolean,
    Date,
    DateTime,
    Duration,
    Record(Vec<(String, Shape)>),
    Table(Box<Shape>),
}

impl Shape {
    /// The shape of a type with `properties`. Nothing: the type lists no fields.
    ///
    /// # Errors
    ///
    /// A type that is not known, or a list that is too deep.
    pub(super) fn read(fields: Fields<'_>, kind: &Value) -> Result<Option<Self>> {
        let properties = kind.get("properties").and_then(Value::as_record);
        if properties.is_none_or(Record::is_empty) {
            return Ok(None);
        }
        Self::of(fields, kind, 0).map(Some)
    }

    fn of(fields: Fields<'_>, kind: &Value, depth: usize) -> Result<Self> {
        if depth > DEEPEST {
            return Err(fields.error("the fields of 'valueType' are too deep"));
        }
        let name = kind
            .get("kind")
            .or_else(|| kind.get("type"))
            .unwrap_or(kind);
        if name.as_record().is_some() {
            return Self::of(fields, name, depth + 1);
        }
        let name = name.as_text().unwrap_or_default();
        let record = || match kind.get("properties").and_then(Value::as_record) {
            Some(properties) if !properties.is_empty() => {
                let all = properties.iter();
                let all = all
                    .map(|(name, kind)| Ok((name.to_owned(), Self::of(fields, kind, depth + 1)?)));
                all.collect::<Result<_>>().map(Self::Record)
            }
            _ => Ok(Self::Any),
        };
        Ok(match name.to_lowercase().as_str() {
            "any" => Self::Any,
            "string" | "text" => Self::Text,
            "number" | "int" | "integer" | "float" | "decimal" => Self::Number,
            "boolean" | "bool" => Self::Boolean,
            "date" => Self::Date,
            "datetime" => Self::DateTime,
            "time" | "duration" => Self::Duration,
            "object" | "record" => match record()? {
                Self::Any => Self::Record(Vec::new()),
                shape => shape,
            },
            "array" | "table" | "list" => Self::Table(Box::new(record()?)),
            _ => return Err(fields.error(format!("the value type '{name}' is not supported"))),
        })
    }

    /// The value with exactly the fields of the definition. A field that is not there is blank.
    ///
    /// # Errors
    ///
    /// The value is of another kind. The error names the field and never shows the value.
    pub(super) fn fit(&self, value: Value) -> Result<Value> {
        self.fit_at(value, "")
    }

    fn fit_at(&self, value: Value, place: &str) -> Result<Value> {
        let wrong = |value: &Value, wanted: &str| {
            let place = if place.is_empty() { "the value" } else { place };
            invalid(format!(
                "ParseValue needs {wanted} for '{place}', but it got {}",
                value.kind()
            ))
        };
        let moment = |value: Value, wanted, read: fn(&str) -> Option<String>| {
            let text = value.as_text().and_then(read);
            text.map(Value::from).ok_or_else(|| wrong(&value, wanted))
        };
        Ok(match (self, value) {
            (Self::Any, value)
            | (Self::Text, value @ Value::Text(_))
            | (Self::Number, value @ Value::Number(_))
            | (Self::Boolean, value @ Value::Boolean(_)) => value,
            (Self::Table(_), Value::Blank) => Value::Table(Vec::new()),
            (_, Value::Blank) => Value::Blank,
            (Self::Text, value) => return Err(wrong(&value, "a text")),
            (Self::Number, value) => return Err(wrong(&value, "a number")),
            (Self::Boolean, value) => return Err(wrong(&value, "true or false")),
            (Self::Date, value) => moment(value, "a date", moment::date)?,
            (Self::DateTime, value) => moment(value, "a date with a time", moment::date_time)?,
            (Self::Duration, value) => moment(value, "a duration", moment::duration)?,
            (Self::Record(fields), Value::Record(record)) if fields.is_empty() => record.into(),
            (Self::Record(fields), Value::Record(mut record)) => {
                let mut fitting = Record::new();
                for (name, shape) in fields {
                    let place = if place.is_empty() {
                        name.clone()
                    } else {
                        format!("{place}.{name}")
                    };
                    let value = record.remove(name).unwrap_or_default();
                    fitting.insert(name.as_str(), shape.fit_at(value, &place)?);
                }
                fitting.into()
            }
            // A table with one record is the record, and a record is a table with one row.
            (Self::Record(_), Value::Table(mut rows)) if rows.len() == 1 => {
                let row = rows.pop().unwrap_or_default();
                match row {
                    Value::Table(_) => return Err(wrong(&row, "a record")),
                    row => self.fit_at(row, place)?,
                }
            }
            (Self::Record(_), value) => return Err(wrong(&value, "a record")),
            (Self::Table(shape), Value::Table(rows)) => {
                let rows = rows.into_iter();
                let rows = rows.map(|row| shape.fit_row(row, place));
                Value::Table(rows.collect::<Result<_>>()?)
            }
            (Self::Table(shape), value @ Value::Record(_)) => {
                Value::Table(vec![shape.fit_row(value, place)?])
            }
            (Self::Table(_), value) => return Err(wrong(&value, "a table")),
        })
    }

    /// A row of a table with fields is a record.
    fn fit_row(&self, row: Value, place: &str) -> Result<Value> {
        let place = format!("{place}[]");
        self.fit_at(row, &place)
    }
}
