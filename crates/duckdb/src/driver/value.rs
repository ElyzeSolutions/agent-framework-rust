//! Values in the form of the driver.

use agent_framework_sql::{SqlValue, driver_error};
use agent_framework_types::{Error, Result};
use agent_framework_vectors::Vector;
use duckdb::ToSql;
use duckdb::arrow::array::{Array, FixedSizeListArray, Float32Array, Float64Array};
use duckdb::types::{TimeUnit, ToSqlOutput, Value, ValueRef};

/// A value that the driver can send.
pub(super) struct Parameter<'a>(pub(super) &'a SqlValue);

impl ToSql for Parameter<'_> {
    fn to_sql(&self) -> duckdb::Result<ToSqlOutput<'_>> {
        let borrowed = ToSqlOutput::Borrowed;
        Ok(match self.0 {
            SqlValue::Null => borrowed(ValueRef::Null),
            SqlValue::Text(text) => borrowed(ValueRef::Text(text.as_bytes())),
            SqlValue::Integer(number) => borrowed(ValueRef::BigInt(*number)),
            SqlValue::Float(number) => borrowed(ValueRef::Double(*number)),
            SqlValue::Bool(value) => borrowed(ValueRef::Boolean(*value)),
            // The statement has a cast for it.
            SqlValue::Uuid(uuid) => ToSqlOutput::Owned(Value::Text(uuid.to_string())),
            SqlValue::Bytes(bytes) => borrowed(ValueRef::Blob(bytes)),
            SqlValue::Date(days) => borrowed(ValueRef::Date32(*days)),
            SqlValue::DateTime(micros) => {
                borrowed(ValueRef::Timestamp(TimeUnit::Microsecond, *micros))
            }
            SqlValue::Json(json) => ToSqlOutput::Owned(Value::Text(json.to_string())),
            SqlValue::Vector(Vector::F32(numbers)) => {
                let numbers = numbers.iter().copied().map(Value::Float);
                ToSqlOutput::Owned(Value::Array(numbers.collect()))
            }
            SqlValue::Vector(Vector::F64(numbers)) => {
                let numbers = numbers.iter().copied().map(Value::Double);
                ToSqlOutput::Owned(Value::Array(numbers.collect()))
            }
            // The dialect changes each vector to one of these two.
            SqlValue::Vector(_) => {
                let text = "DuckDB has only vectors of float32 and float64.";
                return Err(duckdb::Error::ToSqlConversionFailure(text.into()));
            }
        })
    }
}

fn unknown(what: &str) -> Error {
    driver_error("DuckDB", format!("The store does not read {what}."))
}

pub(super) fn read(value: ValueRef<'_>) -> Result<SqlValue> {
    let whole = |number: i128| {
        let number = i64::try_from(number).map_err(|_| unknown("a number of this size"));
        number.map(SqlValue::Integer)
    };
    match value {
        ValueRef::Null => Ok(SqlValue::Null),
        ValueRef::Boolean(value) => Ok(SqlValue::Bool(value)),
        ValueRef::TinyInt(number) => whole(number.into()),
        ValueRef::SmallInt(number) => whole(number.into()),
        ValueRef::Int(number) => whole(number.into()),
        ValueRef::BigInt(number) => whole(number.into()),
        ValueRef::HugeInt(number) => whole(number),
        ValueRef::UTinyInt(number) => whole(number.into()),
        ValueRef::USmallInt(number) => whole(number.into()),
        ValueRef::UInt(number) => whole(number.into()),
        ValueRef::UBigInt(number) => whole(number.into()),
        ValueRef::Float(number) => Ok(SqlValue::Float(number.into())),
        ValueRef::Double(number) => Ok(SqlValue::Float(number)),
        ValueRef::Text(text) => String::from_utf8(text.to_vec())
            .map(SqlValue::Text)
            .map_err(|_| unknown("a text that is not UTF-8")),
        ValueRef::Blob(bytes) => Ok(SqlValue::Bytes(bytes.to_vec())),
        ValueRef::Date32(days) => Ok(SqlValue::Date(days)),
        ValueRef::Timestamp(unit, number) => {
            let micros = match unit {
                TimeUnit::Second => number.checked_mul(1_000_000),
                TimeUnit::Millisecond => number.checked_mul(1000),
                TimeUnit::Microsecond => Some(number),
                TimeUnit::Nanosecond => Some(number.div_euclid(1000)),
            };
            let micros = micros.ok_or_else(|| unknown("this time"))?;
            Ok(SqlValue::DateTime(micros))
        }
        ValueRef::Array(lists, row) => vector(lists, row),
        // Only a table that somebody else made has such columns.
        _ => Err(unknown("the type of a column")),
    }
}

fn vector(lists: &FixedSizeListArray, row: usize) -> Result<SqlValue> {
    let numbers = lists.value(row);
    let any = numbers.as_any();
    let vector = if numbers.null_count() > 0 {
        None
    } else if let Some(numbers) = any.downcast_ref::<Float32Array>() {
        Some(Vector::F32(numbers.values().to_vec()))
    } else {
        let numbers = any.downcast_ref::<Float64Array>();
        numbers.map(|numbers| Vector::F64(numbers.values().to_vec()))
    };
    vector
        .map(SqlValue::Vector)
        .ok_or_else(|| unknown("the numbers of this list"))
}

/// The values of a statement and of its answer, for the tests with the library.
#[cfg(test)]
mod tests {
    use agent_framework_sql::{Row, Statement};
    use duckdb::Connection as Driver;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;
    use crate::connection::Connection;

    fn back(cast: &str, value: SqlValue) -> Row {
        let mut database = Driver::open_in_memory().unwrap();
        let mut statement = Statement::new(format!("SELECT CAST($1 AS {cast})"));
        statement.values = vec![value];
        database.run(&statement).unwrap().remove(0)
    }

    #[test]
    fn a_value_comes_back_as_it_was() {
        for (cast, value) in [
            ("VARCHAR", SqlValue::Null),
            ("VARCHAR", SqlValue::from("é\0")),
            ("BIGINT", SqlValue::Integer(i64::MIN)),
            ("DOUBLE", SqlValue::Float(-0.1)),
            ("BOOLEAN", SqlValue::Bool(true)),
            ("BLOB", SqlValue::Bytes(vec![0, 255])),
            ("DATE", SqlValue::Date(-719_162)),
            ("TIMESTAMP", SqlValue::DateTime(-1)),
            ("FLOAT[2]", SqlValue::Vector(Vector::F32(vec![0.1, -2.0]))),
            ("DOUBLE[2]", SqlValue::Vector(Vector::F64(vec![0.1, -2.0]))),
        ] {
            assert_eq!(back(cast, value.clone()), [value]);
        }
        let uuid = Uuid::max();
        assert_eq!(
            back("UUID", SqlValue::Uuid(uuid)),
            [SqlValue::Text(uuid.to_string())]
        );
        let json = SqlValue::Json(json!({"a": ["é", null]}));
        assert_eq!(back("JSON", json), [SqlValue::from(r#"{"a":["é",null]}"#)]);
    }

    #[test]
    fn a_value_that_no_field_has_is_an_error() {
        let mut database = Driver::open_in_memory().unwrap();
        for text in [
            "SELECT 9223372036854775808",
            "SELECT [1, 2]",
            "SELECT CAST([1.0, NULL] AS FLOAT[2])",
            "SELECT INTERVAL 1 DAY",
        ] {
            assert!(database.run(&Statement::new(text)).is_err(), "{text}");
        }
    }
}
