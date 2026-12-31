//! Values in the binary form of the server.

use std::error::Error as StdError;

use agent_framework_sql::SqlValue;
use agent_framework_vectors::Vector;
use bytes::{BufMut, BytesMut};
use serde_json::Value;
use tokio_postgres::types::{FromSql, IsNull, ToSql, Type, to_sql_checked};
use uuid::Uuid;

type Failure = Box<dyn StdError + Send + Sync>;

/// The days from 1970-01-01 to 2000-01-01, where the server starts to count.
const EPOCH_DAYS: i32 = 10_957;
/// The same way in microseconds.
const EPOCH_MICROS: i64 = 946_684_800_000_000;

/// A value on its way to the server.
#[derive(Debug)]
pub(super) struct Parameter<'a>(pub(super) &'a SqlValue);

impl ToSql for Parameter<'_> {
    fn to_sql(&self, ty: &Type, out: &mut BytesMut) -> Result<IsNull, Failure> {
        let unfit = || Failure::from(format!("A value does not fit the type '{}'.", ty.name()));
        let name = ty.name();
        match (self.0, name) {
            (SqlValue::Null, _) => return Ok(IsNull::Yes),
            (SqlValue::Text(text), "text") => out.put_slice(text.as_bytes()),
            (SqlValue::Integer(number), "int8") => out.put_i64(*number),
            (SqlValue::Float(number), "float8") => out.put_f64(*number),
            (SqlValue::Bool(value), "bool") => out.put_u8(u8::from(*value)),
            (SqlValue::Uuid(uuid), "uuid") => out.put_slice(uuid.as_bytes()),
            (SqlValue::Bytes(bytes), "bytea") => out.put_slice(bytes),
            (SqlValue::Date(days), "date") => {
                out.put_i32(days.checked_sub(EPOCH_DAYS).ok_or_else(unfit)?);
            }
            (SqlValue::DateTime(micros), "timestamptz") => {
                out.put_i64(micros.checked_sub(EPOCH_MICROS).ok_or_else(unfit)?);
            }
            (SqlValue::Json(value), "jsonb") => {
                // The version of the form.
                out.put_u8(1);
                serde_json::to_writer(out.writer(), value)?;
            }
            (SqlValue::Vector(Vector::F32(numbers) | Vector::F16(numbers)), "vector") => {
                out.put_u16(numbers.len().try_into()?);
                out.put_u16(0);
                for number in numbers {
                    out.put_f32(*number);
                }
            }
            _ => return Err(unfit()),
        }
        Ok(IsNull::No)
    }

    /// The text of each statement has the type of each parameter, and `to_sql` checks both.
    fn accepts(_: &Type) -> bool {
        true
    }

    to_sql_checked!();
}

/// A value of a row.
pub(super) struct Cell(pub(super) SqlValue);

fn array<const N: usize>(raw: &[u8]) -> Result<[u8; N], Failure> {
    Ok(raw.try_into()?)
}

impl<'a> FromSql<'a> for Cell {
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Failure> {
        let endless = || Failure::from("The server gave a date without an end.");
        Ok(Self(match ty.name() {
            // `void` is the answer of a function that gives nothing.
            "void" => SqlValue::Null,
            "text" | "varchar" | "bpchar" | "name" => {
                SqlValue::Text(std::str::from_utf8(raw)?.to_owned())
            }
            "int2" => SqlValue::Integer(i16::from_be_bytes(array(raw)?).into()),
            "int4" => SqlValue::Integer(i32::from_be_bytes(array(raw)?).into()),
            "int8" => SqlValue::Integer(i64::from_be_bytes(array(raw)?)),
            "float4" => SqlValue::Float(f32::from_be_bytes(array(raw)?).into()),
            "float8" => SqlValue::Float(f64::from_be_bytes(array(raw)?)),
            "bool" => SqlValue::Bool(array::<1>(raw)? != [0]),
            "uuid" => SqlValue::Uuid(Uuid::from_bytes(array(raw)?)),
            "bytea" => SqlValue::Bytes(raw.to_vec()),
            "date" => match i32::from_be_bytes(array(raw)?) {
                i32::MIN | i32::MAX => return Err(endless()),
                days => SqlValue::Date(days.checked_add(EPOCH_DAYS).ok_or_else(endless)?),
            },
            "timestamptz" => match i64::from_be_bytes(array(raw)?) {
                i64::MIN | i64::MAX => return Err(endless()),
                micros => SqlValue::DateTime(micros.checked_add(EPOCH_MICROS).ok_or_else(endless)?),
            },
            "json" => SqlValue::Json(serde_json::from_slice(raw)?),
            "jsonb" => match raw.split_first() {
                Some((1, text)) => SqlValue::Json(serde_json::from_slice::<Value>(text)?),
                _ => return Err("The server gave JSON in a form that is not known.".into()),
            },
            "vector" => SqlValue::Vector(vector(raw)?),
            name => return Err(format!("The store does not read the type '{name}'.").into()),
        }))
    }

    fn from_sql_null(_: &Type) -> Result<Self, Failure> {
        Ok(Self(SqlValue::Null))
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}

/// The number of dimensions, two bytes without a meaning, and the numbers.
fn vector(raw: &[u8]) -> Result<Vector, Failure> {
    let wrong = || Failure::from("The server gave a vector in a form that is not known.");
    let (count, rest) = raw.split_first_chunk::<2>().ok_or_else(wrong)?;
    let (_, rest) = rest.split_first_chunk::<2>().ok_or_else(wrong)?;
    let (numbers, []) = rest.as_chunks::<4>() else {
        return Err(wrong());
    };
    if numbers.len() != usize::from(u16::from_be_bytes(*count)) {
        return Err(wrong());
    }
    let numbers = numbers.iter().map(|number| f32::from_be_bytes(*number));
    Ok(Vector::F32(numbers.collect()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn there_and_back(value: &SqlValue, ty: &Type) -> SqlValue {
        let mut out = BytesMut::new();
        assert!(matches!(
            Parameter(value).to_sql(ty, &mut out).unwrap(),
            IsNull::No
        ));
        Cell::from_sql(ty, &out).unwrap().0
    }

    #[test]
    fn a_value_comes_back_as_it_was() {
        let vector = Type::new(
            "vector".to_owned(),
            0,
            tokio_postgres::types::Kind::Simple,
            "public".to_owned(),
        );
        for (value, ty) in [
            (SqlValue::from("é"), Type::TEXT),
            (SqlValue::Integer(i64::MIN), Type::INT8),
            (SqlValue::Float(-0.5), Type::FLOAT8),
            (SqlValue::Bool(true), Type::BOOL),
            (SqlValue::Uuid(Uuid::max()), Type::UUID),
            (SqlValue::Bytes(vec![0, 255]), Type::BYTEA),
            (SqlValue::Date(-719_162), Type::DATE),
            (SqlValue::DateTime(1), Type::TIMESTAMPTZ),
            (SqlValue::Json(json!({"a": [1, null]})), Type::JSONB),
            (SqlValue::Vector(Vector::F32(vec![1.0, -0.5])), vector),
        ] {
            assert_eq!(there_and_back(&value, &ty), value);
        }
    }

    /// 2000-01-01 is zero for the server.
    #[test]
    fn a_date_has_the_start_of_the_server() {
        let read = |ty: &Type, raw: &[u8]| Cell::from_sql(ty, raw).map(|cell| cell.0);
        let day = read(&Type::DATE, &0_i32.to_be_bytes()).unwrap();
        assert_eq!(day, SqlValue::Date(10_957));
        assert!(read(&Type::DATE, &i32::MAX.to_be_bytes()).is_err());
        assert!(read(&Type::TIMESTAMPTZ, &i64::MIN.to_be_bytes()).is_err());
    }

    #[test]
    fn a_broken_vector_is_an_error() {
        for raw in [
            &[0_u8, 1][..],
            &[0, 1, 0, 0],
            &[0, 1, 0, 0, 1, 2, 3],
            &[0, 0, 0, 0, 1, 2, 3, 4],
        ] {
            assert!(vector(raw).is_err(), "{raw:?}");
        }
    }

    #[test]
    fn a_value_of_another_type_is_not_sent() {
        let mut out = BytesMut::new();
        let error = Parameter(&SqlValue::from("secret")).to_sql(&Type::INT8, &mut out);
        assert!(!error.err().unwrap().to_string().contains("secret"));
    }
}
