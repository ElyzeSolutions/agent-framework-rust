//! The text of statements for `DuckDB`.

use std::collections::BTreeSet;

use agent_framework_sql::{
    Column, Dialect, Scored, Slot, SqlValue, Statement, Step, Table, Upsert, needs_type, no_options,
};
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::Capabilities;
use agent_framework_vectors::store::time::write_date_time;
use agent_framework_vectors::{
    Definition, Element, Field, FieldType, IndexKind, Key, Metric, Vector, VectorField,
};
use uuid::Uuid;

const NAME: &str = "DuckDB";
const MAX_DIMENSIONS: usize = 100_000;
/// The database has no limit that a program reaches. This one keeps the text of a statement at a size that is still fast.
const MAX_PARAMETERS: usize = 65_535;
const TABLES: &str = "FROM information_schema.tables WHERE table_catalog = current_database() \
                      AND table_schema = current_schema() AND table_type = 'BASE TABLE'";

/// The tables of the current schema of the database.
pub(crate) struct DuckDb;

fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

fn refused(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::Unsupported, text)
}

fn is_json(ty: &FieldType) -> bool {
    matches!(ty, FieldType::List(_) | FieldType::Json)
}

fn has_angle(metric: &Metric) -> bool {
    matches!(
        metric,
        Metric::Default | Metric::CosineDistance | Metric::CosineSimilarity
    )
}

fn column_type(field: &Field) -> Result<String> {
    if let Some(vector) = field.as_vector() {
        let number = if vector.element == Element::Float32 {
            "FLOAT"
        } else {
            "DOUBLE"
        };
        return Ok(format!("{number}[{}]", vector.dimensions));
    }
    let name = match field.ty() {
        Some(FieldType::Text) => "VARCHAR",
        Some(FieldType::Integer) => "BIGINT",
        Some(FieldType::Float) => "DOUBLE",
        Some(FieldType::Bool) => "BOOLEAN",
        Some(FieldType::Uuid) => "UUID",
        Some(FieldType::Bytes) => "BLOB",
        Some(FieldType::Date) => "DATE",
        Some(FieldType::DateTime) => "TIMESTAMPTZ",
        Some(FieldType::List(_) | FieldType::Json) => "JSON",
        _ => return Err(needs_type(field)),
    };
    Ok(name.to_owned())
}

fn check_field(field: &Field) -> Result<()> {
    column_type(field)?;
    if field.is_full_text_indexed() || field.is_indexed() {
        return Err(refused(
            "DuckDB full-text and explicit data indexes are not supported.",
        ));
    }
    let mut names = field.provider_options().keys();
    if names.any(|name| name.starts_with("duckdb.")) {
        return Err(refused("DuckDB provider annotations are not supported."));
    }
    match field.as_vector() {
        Some(vector) if !(1..=MAX_DIMENSIONS).contains(&vector.dimensions) => Err(wrong(format!(
            "Vector field '{}' needs 1 to {MAX_DIMENSIONS} dimensions.",
            field.name()
        ))),
        _ => Ok(()),
    }
}

/// The numbers of a vector as the column has them.
fn adapt_vector(field: &Field, settings: &VectorField, vector: Vector) -> Result<Vector> {
    let vector = vector.into_element(&settings.element).map_err(|error| {
        wrong(format!(
            "Vector field '{}' requires finite numbers of its type.",
            field.name()
        ))
        .with_source(error)
    })?;
    let is_zero = match &vector {
        Vector::F32(numbers) => numbers.iter().all(|number| *number == 0.0),
        Vector::F64(numbers) => numbers.iter().all(|number| *number == 0.0),
        _ => false,
    };
    if is_zero && has_angle(&settings.metric) {
        return Err(wrong(format!(
            "Cosine vector field '{}' requires a nonzero vector.",
            field.name()
        )));
    }
    Ok(vector)
}

impl Dialect for DuckDb {
    fn name(&self) -> &'static str {
        NAME
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::new(NAME)
            .key_types([FieldType::Text, FieldType::Integer, FieldType::Uuid])
            .auto_key_types([FieldType::Text, FieldType::Uuid])
            .elements([Element::Float32, Element::Float64])
            .index_kinds([IndexKind::Default, IndexKind::Flat])
            .metrics([
                Metric::Default,
                Metric::CosineDistance,
                Metric::CosineSimilarity,
                Metric::DotProduct,
                Metric::NegativeDotProduct,
                Metric::EuclideanDistance,
            ])
    }

    fn check(&self, definition: &Definition) -> Result<()> {
        let mut names = BTreeSet::new();
        for field in definition.fields() {
            check_field(field)?;
            // The database does not see a difference between `a` and `A`, but it sees one between `ä` and `Ä`.
            if !names.insert(field.storage_name().to_ascii_lowercase()) {
                return Err(wrong("DuckDB column names must be unique ignoring case."));
            }
        }
        Ok(())
    }

    fn quote(&self, name: &str) -> Result<String> {
        if name.is_empty() || name.contains('\0') {
            return Err(wrong(
                "DuckDB identifiers must be nonempty strings without NUL.",
            ));
        }
        Ok(format!("\"{}\"", name.replace('"', "\"\"")))
    }

    fn placeholder(&self, number: usize, slot: Slot<'_>) -> String {
        let Slot::Field(field) = slot else {
            return format!("${number}");
        };
        let needs_cast = matches!(
            field.ty(),
            None | Some(FieldType::Uuid | FieldType::DateTime)
        );
        match column_type(field) {
            Ok(ty) if needs_cast => format!("CAST(${number} AS {ty})"),
            _ => format!("${number}"),
        }
    }

    fn max_parameters(&self) -> usize {
        MAX_PARAMETERS
    }

    fn adapt(&self, field: &Field, value: SqlValue) -> Result<SqlValue> {
        match (value, field.as_vector()) {
            (SqlValue::Vector(vector), Some(settings)) => {
                adapt_vector(field, settings, vector).map(SqlValue::Vector)
            }
            // The type of a time that a driver can send has no zone. The database would read it in the zone of the computer.
            (SqlValue::DateTime(micros), _) => {
                write_date_time(micros).map(SqlValue::Text).ok_or_else(|| {
                    wrong(format!(
                        "Field '{}' needs a time in the years 0 to 9999.",
                        field.name()
                    ))
                })
            }
            (value, _) => Ok(value),
        }
    }

    fn has_equality(&self, ty: &FieldType) -> bool {
        !is_json(ty)
    }

    fn has_order(&self, ty: &FieldType) -> bool {
        matches!(
            ty,
            FieldType::Text
                | FieldType::Integer
                | FieldType::Float
                | FieldType::Date
                | FieldType::DateTime
        )
    }

    fn can_sort(&self, ty: &FieldType) -> bool {
        !is_json(ty)
    }

    fn create(&self, table: &Table, options: &JsonMap) -> Result<Vec<Step>> {
        no_options(options)?;
        let columns = table.columns.iter().map(|Column { field, text, .. }| {
            let key = if field.is_key() { " PRIMARY KEY" } else { "" };
            Ok(format!("{text} {}{key}", column_type(field)?))
        });
        let columns = columns.collect::<Result<Vec<_>>>()?.join(", ");
        let text = format!("CREATE TABLE IF NOT EXISTS {} ({columns})", table.text);
        Ok(vec![Step::run(Statement::new(text))])
    }

    /// The names are compared as the database does it: only the letters A to Z have no case. The collation of the connection can be
    /// another one, so the statement has its own.
    fn find_table(&self, name: &str) -> Statement {
        let folded = |text: &str| {
            format!(
                "(translate({text}, 'ABCDEFGHIJKLMNOPQRSTUVWXYZ', 'abcdefghijklmnopqrstuvwxyz') COLLATE \"C\")"
            )
        };
        let text = format!(
            "SELECT 1 {TABLES} AND {} = {}",
            folded("table_name"),
            folded("$1")
        );
        Statement::new(text).value(name)
    }

    fn list_tables(&self) -> Statement {
        Statement::new(format!("SELECT table_name {TABLES} ORDER BY table_name"))
    }

    fn upsert(&self, table: &Table) -> Upsert {
        let columns = table.columns.iter().enumerate();
        let (names, places): (Vec<_>, Vec<_>) = columns
            .map(|(index, column)| {
                let place = self.placeholder(index + 1, Slot::Field(&column.field));
                (column.text.as_str(), place)
            })
            .unzip();
        let set: Vec<_> = table
            .others()
            .map(|column| format!("{0} = EXCLUDED.{0}", column.text))
            .collect();
        let change = if set.is_empty() {
            "NOTHING".to_owned()
        } else {
            format!("UPDATE SET {}", set.join(", "))
        };
        Upsert {
            text: format!(
                "INSERT INTO {} ({}) VALUES ({}) ON CONFLICT ({}) DO {change}",
                table.text,
                names.join(", "),
                places.join(", "),
                table.key.text
            ),
            returns_key: false,
        }
    }

    fn make_key(&self, ty: &FieldType) -> Option<Key> {
        match ty {
            FieldType::Text => Some(Key::from(Uuid::new_v4().to_string())),
            FieldType::Uuid => Some(Key::from(Uuid::new_v4())),
            _ => None,
        }
    }

    fn score(
        &self,
        table: &Table,
        column: &Column,
        vector: &VectorField,
        parameter: &str,
    ) -> Scored {
        let column = format!("t.{}", column.text);
        let distance = match &vector.metric {
            Metric::DotProduct | Metric::NegativeDotProduct => {
                format!("-array_inner_product({column}, {parameter})")
            }
            Metric::EuclideanDistance => format!("array_distance({column}, {parameter})"),
            // A vector without a direction comes only from another program. It must not stop the search.
            _ => format!(
                "CASE WHEN array_inner_product({column}, {column}) = 0 THEN NULL \
                 ELSE array_cosine_distance({column}, {parameter}) END"
            ),
        };
        Scored {
            from: format!(
                "{} AS t CROSS JOIN LATERAL (SELECT {distance} AS value) AS scores",
                table.text
            ),
            distance: "scores.value".to_owned(),
            is_number: "isfinite(scores.value)".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use agent_framework_sql::translate;
    use agent_framework_vectors::conformance::check_translation;

    use super::*;

    #[test]
    fn no_value_gets_into_the_text() {
        check_translation(|condition| Ok(translate(&DuckDb, condition)?.text))
            .unwrap()
            .assert();
    }
}
