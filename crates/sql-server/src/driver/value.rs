//! Values in the form of the driver.

use std::borrow::Cow;

use agent_framework_sql::{Row, SqlValue, driver_error};
use agent_framework_types::Result;
use tiberius::ColumnData;
use tiberius::time::{Date, DateTime2, Time};

/// The days from 0001-01-01, where the server starts to count, to 1970-01-01.
const EPOCH_DAYS: i32 = 719_162;
const MICROS_OF_A_DAY: i64 = 86_400_000_000;
/// A count of days has 3 bytes. The driver panics for a bigger one.
const MAX_DAYS: u32 = 1 << 24;

/// A value that the driver can send. It is its own type, because the driver has a trait for it.
pub(super) struct Parameter<'a>(ColumnData<'a>);

impl<'a> tiberius::IntoSql<'a> for Parameter<'a> {
    fn into_sql(self) -> ColumnData<'a> {
        self.0
    }
}

pub(super) fn parameter(value: &SqlValue) -> Result<Parameter<'_>> {
    let unfit = || {
        driver_error(
            "SQL Server",
            "A value does not fit the types of the server.",
        )
    };
    Ok(Parameter(match value {
        // The server changes a text without a value to each type of a column.
        SqlValue::Null => ColumnData::String(None),
        SqlValue::Text(text) => ColumnData::String(Some(Cow::Borrowed(text))),
        SqlValue::Integer(number) => ColumnData::I64(Some(*number)),
        SqlValue::Float(number) => ColumnData::F64(Some(*number)),
        SqlValue::Bool(value) => ColumnData::Bit(Some(*value)),
        SqlValue::Uuid(uuid) => ColumnData::Guid(Some(*uuid)),
        SqlValue::Bytes(bytes) => ColumnData::Binary(Some(Cow::Borrowed(bytes))),
        SqlValue::Date(days) => ColumnData::Date(Some(date(*days).ok_or_else(unfit)?)),
        SqlValue::DateTime(micros) => {
            let days = i32::try_from(micros.div_euclid(MICROS_OF_A_DAY)).ok();
            let day = days.and_then(date).ok_or_else(unfit)?;
            // The server counts parts of 100 nanoseconds.
            let time = micros.rem_euclid(MICROS_OF_A_DAY).unsigned_abs() * 10;
            ColumnData::DateTime2(Some(DateTime2::new(day, Time::new(time, 7))))
        }
        SqlValue::Json(json) => ColumnData::String(Some(Cow::Owned(json.to_string()))),
        // The dialect has made a text of it.
        SqlValue::Vector(_) => return Err(unfit()),
    }))
}

fn date(days: i32) -> Option<Date> {
    let days = u32::try_from(days.checked_add(EPOCH_DAYS)?).ok()?;
    (days < MAX_DAYS).then(|| Date::new(days))
}

fn days(date: Date) -> Option<i32> {
    i32::try_from(date.days()).ok()?.checked_sub(EPOCH_DAYS)
}

fn micros(value: DateTime2) -> Option<i64> {
    let time = value.time();
    let part = 10_u64.checked_pow(time.scale().into())?;
    let micros = u128::from(time.increments()) * 1_000_000 / u128::from(part);
    let start = i64::from(days(value.date())?).checked_mul(MICROS_OF_A_DAY)?;
    start.checked_add(i64::try_from(micros).ok()?)
}

pub(super) fn read_row(row: tiberius::Row) -> Result<Row> {
    row.into_iter().map(read).collect()
}

fn read(value: ColumnData<'static>) -> Result<SqlValue> {
    let unknown =
        |what: &str| driver_error("SQL Server", format!("The store does not read {what}."));
    let endless = || unknown("this time");
    let value = match value {
        ColumnData::U8(number) => number.map(|number| SqlValue::Integer(number.into())),
        ColumnData::I16(number) => number.map(|number| SqlValue::Integer(number.into())),
        ColumnData::I32(number) => number.map(|number| SqlValue::Integer(number.into())),
        ColumnData::I64(number) => number.map(SqlValue::Integer),
        ColumnData::F32(number) => number.map(|number| SqlValue::Float(number.into())),
        ColumnData::F64(number) => number.map(SqlValue::Float),
        ColumnData::Bit(value) => value.map(SqlValue::Bool),
        ColumnData::String(text) => text.map(|text| SqlValue::Text(text.into_owned())),
        ColumnData::Guid(uuid) => uuid.map(SqlValue::Uuid),
        ColumnData::Binary(bytes) => bytes.map(|bytes| SqlValue::Bytes(bytes.into_owned())),
        ColumnData::Date(None) | ColumnData::DateTime2(None) => None,
        ColumnData::Date(Some(date)) => Some(SqlValue::Date(days(date).ok_or_else(endless)?)),
        ColumnData::DateTime2(Some(time)) => {
            Some(SqlValue::DateTime(micros(time).ok_or_else(endless)?))
        }
        // Only a table that somebody else made has such columns.
        _ => return Err(unknown("the type of a column")),
    };
    Ok(value.unwrap_or(SqlValue::Null))
}

#[cfg(test)]
mod tests {
    use agent_framework_vectors::Vector;
    use serde_json::json;
    use tiberius::IntoSql;
    use uuid::Uuid;

    use super::*;

    fn sent(value: &SqlValue) -> ColumnData<'_> {
        parameter(value).ok().unwrap().into_sql()
    }

    #[test]
    fn a_value_comes_back_as_it_was() {
        for value in [
            SqlValue::Null,
            SqlValue::from("é"),
            SqlValue::Integer(i64::MIN),
            SqlValue::Float(-0.5),
            SqlValue::Bool(true),
            SqlValue::Uuid(Uuid::max()),
            SqlValue::Bytes(vec![0, 255]),
            SqlValue::Date(-719_162),
            SqlValue::Date(2_932_896),
            SqlValue::DateTime(-1),
            SqlValue::DateTime(1_234_567_890_123_456),
        ] {
            let sent = match sent(&value) {
                ColumnData::String(text) => {
                    ColumnData::String(text.map(|text| Cow::Owned(text.into_owned())))
                }
                ColumnData::Binary(bytes) => {
                    ColumnData::Binary(bytes.map(|bytes| Cow::Owned(bytes.into_owned())))
                }
                ColumnData::I64(number) => ColumnData::I64(number),
                ColumnData::F64(number) => ColumnData::F64(number),
                ColumnData::Bit(value) => ColumnData::Bit(value),
                ColumnData::Guid(uuid) => ColumnData::Guid(uuid),
                ColumnData::Date(date) => ColumnData::Date(date),
                ColumnData::DateTime2(time) => ColumnData::DateTime2(time),
                other => panic!("{other:?}"),
            };
            assert_eq!(read(sent).unwrap(), value);
        }
        let json = SqlValue::Json(json!(["é", null]));
        assert_eq!(sent(&json), ColumnData::String(Some("[\"é\",null]".into())));
    }

    #[test]
    fn a_time_has_the_start_and_the_parts_of_the_server() {
        let first = DateTime2::new(Date::new(719_162), Time::new(15, 1));
        assert_eq!(micros(first), Some(1_500_000));
        let ColumnData::DateTime2(Some(time)) = sent(&SqlValue::DateTime(-1)) else {
            panic!("no time");
        };
        assert_eq!(time.date().days(), 719_161);
        assert_eq!(time.time().increments(), 863_999_999_990);
    }

    #[test]
    fn a_value_that_the_server_cannot_have_is_an_error() {
        for value in [
            SqlValue::Date(i32::MIN),
            SqlValue::Date(i32::MAX),
            SqlValue::DateTime(i64::MIN),
            SqlValue::DateTime(i64::MAX),
            SqlValue::Vector(Vector::F32(vec![1.0])),
        ] {
            assert!(parameter(&value).is_err());
        }
        assert!(read(ColumnData::DateTime(None)).is_err());
    }
}
