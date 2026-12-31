//! Values in the form of the driver.

use agent_framework_sql::{Row, SqlValue, driver_error};
use agent_framework_types::{Error, Result};
use agent_framework_vectors::Vector;
use oracledb::{DbType, FromDbValue, OracleNumber, ToDbValue, VectorData};

type Parameter = Box<dyn ToDbValue>;

/// The values of one statement.
pub(super) fn of_statement(values: &[SqlValue]) -> Result<Vec<Parameter>> {
    let null = oracledb::DB_TYPE_VARCHAR;
    values.iter().map(|value| parameter(value, null)).collect()
}

/// The values of many runs of one statement. The server wants one type for each column, also when its first value is null.
pub(super) fn of_columns(rows: &[Vec<SqlValue>]) -> Result<Vec<Vec<Parameter>>> {
    let count = rows.iter().map(Vec::len).max().unwrap_or_default();
    let mut types = vec![oracledb::DB_TYPE_VARCHAR; count];
    for (column, ty) in types.iter_mut().enumerate() {
        let mut values = rows.iter().filter_map(|row| row.get(column));
        if let Some(value) = values.find(|value| **value != SqlValue::Null) {
            *ty = parameter(value, ty)?.db_type();
        }
    }
    let rows = rows.iter().map(|row| {
        let values = row.iter().zip(&types);
        values.map(|(value, ty)| parameter(value, ty)).collect()
    });
    rows.collect()
}

fn parameter(value: &SqlValue, null: &'static DbType) -> Result<Parameter> {
    Ok(match value {
        SqlValue::Null => Box::new(null),
        SqlValue::Text(text) => Box::new(text.clone()),
        SqlValue::Integer(number) => Box::new(*number),
        SqlValue::Float(number) => Box::new(*number),
        SqlValue::Bool(value) => Box::new(*value),
        SqlValue::Uuid(uuid) => Box::new(uuid.to_string()),
        SqlValue::Bytes(bytes) => Box::new(bytes.clone()),
        SqlValue::Vector(vector) => {
            let numbers = match vector {
                Vector::F32(numbers) => VectorData::Float32(numbers.clone()),
                Vector::F64(numbers) => VectorData::Float64(numbers.clone()),
                Vector::I8(numbers) => VectorData::Int8(numbers.clone()),
                // The dialect changes each vector to one of these.
                _ => return Err(unknown("a vector of this kind")),
            };
            Box::new(oracledb::Vector::Dense(numbers))
        }
        // The dialect has no fields for them.
        SqlValue::Date(_) | SqlValue::DateTime(_) | SqlValue::Json(_) => {
            return Err(unknown("dates, times and JSON"));
        }
    })
}

fn unknown(what: &str) -> Error {
    driver_error("Oracle", format!("The store does not know {what}."))
}

pub(super) fn read(row: &oracledb::Row) -> Result<Row> {
    let columns = row.columns().iter().enumerate();
    let values = columns.map(|(column, about)| read_one(row, column, about.db_type()));
    values.collect()
}

fn read_one(row: &oracledb::Row, column: usize, ty: &DbType) -> Result<SqlValue> {
    fn get<'a, T: FromDbValue<'a>>(
        row: &'a oracledb::Row,
        column: usize,
        value: impl FnOnce(T) -> Result<SqlValue>,
    ) -> Result<SqlValue> {
        let found: Option<T> = row.get(column).map_err(super::failed)?;
        found.map_or(Ok(SqlValue::Null), value)
    }
    let is = |types: &[&DbType]| types.contains(&ty);
    if is(&[oracledb::DB_TYPE_NUMBER, oracledb::DB_TYPE_BINARY_INTEGER]) {
        return get(row, column, |number: OracleNumber| of_number(&number));
    }
    if is(&[
        oracledb::DB_TYPE_VARCHAR,
        oracledb::DB_TYPE_NVARCHAR,
        oracledb::DB_TYPE_CHAR,
        oracledb::DB_TYPE_NCHAR,
        oracledb::DB_TYPE_CLOB,
        oracledb::DB_TYPE_NCLOB,
    ]) {
        return get(row, column, |text| Ok(SqlValue::Text(text)));
    }
    if is(&[oracledb::DB_TYPE_VECTOR]) {
        return get(row, column, of_vector);
    }
    if is(&[oracledb::DB_TYPE_BINARY_DOUBLE]) {
        return get(row, column, |number| Ok(SqlValue::Float(number)));
    }
    if is(&[oracledb::DB_TYPE_BINARY_FLOAT]) {
        return get(row, column, |number: f32| {
            Ok(SqlValue::Float(number.into()))
        });
    }
    if is(&[oracledb::DB_TYPE_BOOLEAN]) {
        return get(row, column, |value| Ok(SqlValue::Bool(value)));
    }
    // Only a table that somebody else made has such columns.
    Err(unknown("the type of a column"))
}

/// A number of the server has up to 38 digits.
fn of_number(number: &OracleNumber) -> Result<SqlValue> {
    let text = number.to_string();
    if let Ok(whole) = text.parse() {
        return Ok(SqlValue::Integer(whole));
    }
    let float = text.parse().map_err(|_| unknown("this number"))?;
    Ok(SqlValue::Float(float))
}

fn of_vector(vector: oracledb::Vector) -> Result<SqlValue> {
    Ok(SqlValue::Vector(match vector {
        oracledb::Vector::Dense(VectorData::Float32(numbers)) => Vector::F32(numbers),
        oracledb::Vector::Dense(VectorData::Float64(numbers)) => Vector::F64(numbers),
        oracledb::Vector::Dense(VectorData::Int8(numbers)) => Vector::I8(numbers),
        _ => return Err(unknown("a vector of this kind")),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The server takes the types of a batch from its first list. A null there must not make the column a text.
    #[test]
    fn a_column_has_one_type_also_when_it_starts_with_null() {
        let vector = || SqlValue::Vector(Vector::F64(vec![1.0]));
        let rows = [
            vec!["a".into(), SqlValue::Null, SqlValue::Null, SqlValue::Null],
            vec!["b".into(), 1.5.into(), vector(), SqlValue::Null],
        ];
        let rows = of_columns(&rows).unwrap();
        let types = |row: &[Parameter]| -> Vec<_> { row.iter().map(|one| one.db_type()).collect() };
        let expected = [
            oracledb::DB_TYPE_VARCHAR,
            oracledb::DB_TYPE_BINARY_DOUBLE,
            oracledb::DB_TYPE_VECTOR,
            oracledb::DB_TYPE_VARCHAR,
        ];
        assert_eq!(types(&rows[0]), expected);
        assert_eq!(types(&rows[1]), expected);
    }
}
