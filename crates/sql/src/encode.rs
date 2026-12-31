//! JSON of a record to the values of a row.

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::time::{read_date, read_date_time};
use agent_framework_vectors::{Field, FieldType, Vector};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;
use uuid::Uuid;

use crate::dialect::Dialect;
use crate::value::SqlValue;

/// The value of a key or data field. It never changes the type of a value: the text `1` is no number.
pub(crate) fn encode(dialect: &dyn Dialect, field: &Field, value: &Value) -> Result<SqlValue> {
    if value.is_null() {
        if field.is_key() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!("{} keys cannot be null.", dialect.name()),
            ));
        }
        return Ok(SqlValue::Null);
    }
    dialect.adapt(field, read(field, value)?)
}

fn read(field: &Field, value: &Value) -> Result<SqlValue> {
    let ty = field.ty().unwrap_or(&FieldType::Json);
    let name = field.name();
    let wrong = |text: String| Error::new(ErrorKind::InvalidValue, text);
    let wrong_type = || {
        Error::new(
            ErrorKind::InvalidType,
            format!("Field '{name}' requires a value of type '{ty}'."),
        )
    };
    let text = || value.as_str().ok_or_else(wrong_type);
    Ok(match ty {
        FieldType::Text => SqlValue::Text(text()?.to_owned()),
        FieldType::Integer => match value {
            // The number 3.0 is no integer here: JSON keeps the difference.
            Value::Number(number) if !number.is_f64() => {
                SqlValue::Integer(number.as_i64().ok_or_else(|| {
                    wrong(format!("Field '{name}' exceeds the 64-bit integer range."))
                })?)
            }
            _ => return Err(wrong_type()),
        },
        FieldType::Float => SqlValue::Float(value.as_f64().ok_or_else(wrong_type)?),
        FieldType::Bool => SqlValue::Bool(value.as_bool().ok_or_else(wrong_type)?),
        FieldType::Uuid => SqlValue::Uuid(Uuid::parse_str(text()?).map_err(|error| {
            wrong(format!("Field '{name}' requires a valid UUID.")).with_source(error)
        })?),
        FieldType::Bytes => SqlValue::Bytes(STANDARD.decode(text()?).map_err(|error| {
            wrong(format!("Field '{name}' requires bytes as a base64 text.")).with_source(error)
        })?),
        FieldType::Date => SqlValue::Date(
            read_date(text()?)
                .ok_or_else(|| wrong(format!("Field '{name}' requires a date like 2026-10-16.")))?,
        ),
        FieldType::DateTime => {
            let micros = read_date_time(text()?).ok_or_else(|| {
                wrong(format!(
                    "Datetime field '{name}' requires a time with a timezone, like 2026-10-16T01:00:00Z."
                ))
            })?;
            SqlValue::DateTime(micros)
        }
        FieldType::List(_) if !value.is_array() => return Err(wrong_type()),
        FieldType::List(_) | FieldType::Json => SqlValue::Json(value.clone()),
        _ => return Err(needs_type(field)),
    })
}

/// The error for a type that a store does not have.
#[must_use]
pub fn needs_type(field: &Field) -> Error {
    let ty = field.ty().map_or_default(ToString::to_string);
    Error::new(
        ErrorKind::Unsupported,
        format!(
            "Field '{}' needs a supported explicit type; got '{ty}'.",
            field.name()
        ),
    )
}

/// The value of a vector field.
pub(crate) fn encode_vector(
    dialect: &dyn Dialect,
    field: &Field,
    vector: Option<Vector>,
) -> Result<SqlValue> {
    let Some(vector) = vector else {
        return Ok(SqlValue::Null);
    };
    let name = field.name();
    let is_finite = match &vector {
        Vector::F32(values) | Vector::F16(values) => values.iter().all(|value| value.is_finite()),
        Vector::F64(values) => values.iter().all(|value| value.is_finite()),
        Vector::Bits(_) | Vector::Other(_) => {
            return Err(Error::new(
                ErrorKind::InvalidType,
                format!(
                    "Vector field '{name}' requires a dense numeric vector, not text or bytes."
                ),
            ));
        }
        _ => true,
    };
    if !is_finite {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            format!("Vector field '{name}' requires finite numbers."),
        ));
    }
    dialect.adapt(field, SqlValue::Vector(vector))
}
