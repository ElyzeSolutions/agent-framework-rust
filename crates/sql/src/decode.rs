//! The values of a row to the JSON of a record.

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::StoredRecord;
use agent_framework_vectors::store::time::{write_date, write_date_time};
use agent_framework_vectors::{Field, FieldType, Vector, VectorField};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Number, Value, json};
use uuid::Uuid;

use crate::table::Column;
use crate::value::{Row, SqlValue};

/// Reads the values of these columns.
pub(crate) fn decode(store: &str, columns: &[&Column], row: Row) -> Result<StoredRecord> {
    if row.len() != columns.len() {
        return Err(Error::new(
            ErrorKind::IntegrationInvalidResponse,
            format!("{store} returned a row with an unexpected column count."),
        ));
    }
    let mut record = StoredRecord::default();
    for (column, value) in columns.iter().zip(row) {
        let field = &column.field;
        let name = field.storage_name().to_owned();
        let wrong = || {
            Error::new(
                ErrorKind::IntegrationInvalidResponse,
                format!("{store} returned an invalid value for '{}'.", field.name()),
            )
        };
        match field.as_vector() {
            Some(_) if value == SqlValue::Null => {}
            Some(settings) => {
                let vector = vector_of(value, settings).ok_or_else(wrong)?;
                record.vectors.insert(name, vector);
            }
            None => {
                record
                    .values
                    .insert(name, json_of(value, field).ok_or_else(wrong)?);
            }
        }
    }
    Ok(record)
}

/// `None`: the value is no vector of this field.
fn vector_of(value: SqlValue, settings: &VectorField) -> Option<Vector> {
    let vector = match value {
        SqlValue::Vector(vector) => vector.into_element(&settings.element).ok()?,
        // A driver without vectors gives them as a JSON text.
        SqlValue::Text(text) => {
            let list: Value = serde_json::from_str(&text).ok()?;
            let list = list.is_array().then_some(list)?;
            Vector::from_json(list, &settings.element).ok()??
        }
        _ => return None,
    };
    let fits = vector.dimensions() == Some(settings.dimensions);
    fits.then_some(vector)
}

/// The value of a key or data field. `None`: the value does not have the type of the field.
pub(crate) fn json_of(value: SqlValue, field: &Field) -> Option<Value> {
    let ty = field.ty().unwrap_or(&FieldType::Json);
    Some(match (ty, value) {
        (_, SqlValue::Null) => Value::Null,
        (FieldType::Text, SqlValue::Text(text)) => json!(text),
        (FieldType::Integer, SqlValue::Integer(number)) => json!(number),
        (FieldType::Integer, SqlValue::Float(number)) => json!(small_whole(number)?),
        (FieldType::Float, SqlValue::Float(number)) => Value::Number(Number::from_f64(number)?),
        #[expect(
            clippy::cast_precision_loss,
            reason = "the column has floats; the driver only gave a whole one in another form"
        )]
        (FieldType::Float, SqlValue::Integer(number)) => json!(number as f64),
        (FieldType::Bool, SqlValue::Bool(value)) => json!(value),
        // A database without booleans keeps them as 0 and 1.
        (FieldType::Bool, SqlValue::Integer(number @ (0 | 1))) => json!(number == 1),
        (FieldType::Uuid, SqlValue::Uuid(uuid)) => json!(uuid.to_string()),
        (FieldType::Uuid, SqlValue::Text(text)) => {
            json!(Uuid::parse_str(&text).ok()?.to_string())
        }
        (FieldType::Bytes, SqlValue::Bytes(bytes)) => json!(STANDARD.encode(bytes)),
        (FieldType::Date, SqlValue::Date(days)) => json!(write_date(days)?),
        (FieldType::DateTime, SqlValue::DateTime(micros)) => json!(write_date_time(micros)?),
        (FieldType::List(_) | FieldType::Json, value) => {
            let value = match value {
                SqlValue::Json(value) => value,
                SqlValue::Text(text) => serde_json::from_str(&text).ok()?,
                _ => return None,
            };
            if matches!(ty, FieldType::List(_)) && !(value.is_array() || value.is_null()) {
                return None;
            }
            value
        }
        _ => return None,
    })
}

/// A float that is a whole number and that no rounding has changed.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the check before it keeps the number inside of the range"
)]
fn small_whole(number: f64) -> Option<i64> {
    (number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0).then_some(number as i64)
}
